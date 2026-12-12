//! «Распаковать» (design note §3.3): selected entries or the whole archive into
//! - **a new mod** «<архив> (распаковано)» — built in `<instance>\dxmod\staging\extract-<id>\`
//!   (or `<mods>\.dxmod-extract-<id>\` when the mods folder is on another volume), moved into
//!   `mods\` with one rename (the commit point), then put into `modlist.txt` DISABLED directly
//!   above the archive's mod, after a profile backup, as one «Машина времени» event; or
//! - **a folder outside the build** the owner picks, always into a new subfolder
//!   «<архив> (распаковано <время>)».
//!
//! Never into Overwrite or an existing mod; every file is `create_new` (a name that exists is
//! skipped and reported), so no write ever goes through a hard link of «Склад без дублей».
//! The journal `extract.json` (phases `writing` → `moving` → `moved` → `listed`) makes a power
//! cut harmless: at open `writing` removes the staging folder, `moving` decides by which side of
//! the rename the folder is on, `moved` finishes the list, `listed` only cleans up. Recovery never
//! touches a folder whose name differs from the journal's, a staging folder outside the journal
//! folder (or `<mods>\.dxmod-extract-<id>`), or a target outside the current mods folder; an
//! extraction given up removes its journal FIRST, so a `moving` journal never outlives its
//! staging folder (which recovery would read as «moved» and list whatever sits at the target).
//!
//! While an extraction into a new mod runs, launches, restores, «Склад», installs, hunts,
//! try-ons and profile switches refuse ([`Core::archives_writes_allowed`]); right before the
//! move it checks them all again (and the target name), and gives up with nothing in `mods\`
//! when one of them started anyway. The list is written only while the journal's profile is
//! the active one (its backup and «Машина времени» event belong to it): a journal of another
//! profile waits at `moved` until that profile is opened.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use doryx_core::ModKind;
use doryx_core::text::{eq_fold, fold_case};
use doryx_insight::bsa::BsaDirectory;
use doryx_insight::bsa::extract::{ExtractRequest, extract, remove_created, remove_empty_tree, safe_rel_path, unpacked_total};
use serde::{Deserialize, Serialize};

use super::model::*;
use super::{BUSY_NEW_MOD, ListState, TASK_EXTRACT, size_ru};
use crate::api::{TaskOutcome, TimelineEventKind};
use crate::error::{AppError, AppResult};
use crate::install::STAGING_DIR;
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};

/// The journal file in the staging folder.
pub const JOURNAL: &str = "extract.json";
/// Prefix of a staging folder (`extract-<id>`).
pub const PREFIX: &str = "extract-";
/// Kept free on the target volume beyond the unpacked size.
const SPARE: u64 = 1 << 30;

/// A progress hook: (files written, the folder they go to).
pub(crate) type ProgressHook = Arc<dyn Fn(u64, &Path) + Send + Sync>;

/// Test hooks.
#[derive(Default, Clone)]
pub(crate) struct Hooks {
    /// Called with the files written so far and the folder they go to (a test cancels
    /// mid-way, or puts a hard link at a target, from here).
    pub progress: Option<ProgressHook>,
    /// A simulated power cut right after this phase is written (`writing`, `moving`, `moved`,
    /// `listed`) or right after the rename into `mods\` (`renamed`: the journal still says
    /// `moving`): the call returns an error and leaves everything as a cut would.
    pub cut_after: Option<&'static str>,
    /// The first journal write fails (a full or read-only disk).
    pub journal_fails: bool,
}

/// Where an extraction is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Phase {
    Writing,
    Moving,
    Moved,
    Listed,
}

/// `extract.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Journal {
    pub id: String,
    pub phase: Phase,
    pub profile: String,
    /// The new mod's folder name.
    pub name: String,
    /// Where the files are written (`…\<name>`).
    pub stage: PathBuf,
    /// `<mods>\<name>`.
    pub target: PathBuf,
    /// The mod it goes directly above (`None`: the start of the list, or the end with `atEnd`).
    pub above: Option<String>,
    pub at_end: bool,
    pub archive: String,
    pub created: String,
}

fn journal_dir(dxmod: &Path, id: &str) -> PathBuf {
    dxmod.join(STAGING_DIR).join(format!("{PREFIX}{id}"))
}

fn write_journal(dir: &Path, j: &Journal) -> AppResult<()> {
    let data = serde_json::to_vec_pretty(j).map_err(|e| AppError::new(e.to_string()))?;
    crate::timeline::store::write_durable(&dir.join(JOURNAL), &data)
        .map_err(|e| AppError::new(format!("Не удалось записать журнал распаковки: {e}")))
}

fn new_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// The volume of a path (`D:`, `\\server\share`), folded.
fn volume(p: &Path) -> String {
    match p.components().next() {
        Some(Component::Prefix(x)) => fold_case(&x.as_os_str().to_string_lossy()).into_owned(),
        _ => String::new(),
    }
}

/// A path for comparisons: canonical when it exists, folded, without a trailing separator.
fn norm(p: &Path) -> String {
    let c = std::fs::canonicalize(p).unwrap_or_else(|_| doryx_core::paths::absolute(p));
    let s = c.to_string_lossy();
    let s = s.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}")).unwrap_or_else(|| s.strip_prefix(r"\\?\").unwrap_or(&s).to_string());
    fold_case(s.trim_end_matches('\\')).into_owned()
}

/// `child` is `parent` or inside it.
fn inside(child: &str, parent: &str) -> bool {
    !parent.is_empty() && (child == parent || child.starts_with(&format!("{parent}\\")))
}

/// The first free name `base`, `base 2`, `base 3`… in `dir`.
fn free_name(dir: &Path, base: &str) -> String {
    if !dir.join(base).exists() {
        return base.to_string();
    }
    (2..10_000)
        .map(|k| format!("{base} {k}"))
        .find(|n| !dir.join(n).exists())
        .unwrap_or_else(|| format!("{base} {}", new_id()))
}

/// The archive name without its extension.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn gb(b: u64) -> String {
    format!("{:.1}", b as f64 / (1u64 << 30) as f64).replace('.', ",")
}

/// A folder name for the new mod: the installer's rules (`validate_mod_name`: no `<>:"/\|?*`
/// or control characters, no device name, not `overwrite`, no `_separator` ending — MO2 reads
/// that as a separator —, at most 200 characters; repeated spaces and a trailing dot or space
/// trimmed), no leading «.» (doryx-core, MO2 and «Склад» skip such folders), and a name the
/// extraction's own path check accepts (`COM¹`, `CONIN$`…). Returns the name to use.
pub(crate) fn new_mod_name(raw: &str) -> Result<String, String> {
    let n = doryx_install::archive::paths::validate_mod_name(raw)?;
    if n.starts_with('.') {
        return Err("Имя мода не может начинаться с точки: такие папки DXMod, MO2 и «Склад» пропускают.".into());
    }
    if let Err(why) = safe_rel_path(&n) {
        return Err(format!("Имя «{n}» не подходит для папки мода: {why}."));
    }
    Ok(n)
}

/// «игру», «игру и MO2», «игру, MO2 и xEdit».
fn join_ru(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} и {last}", rest.join(", ")),
    }
}

/// Gives up an extraction that did not reach `mods\`: the journal FIRST (a cut in between
/// must never leave a `moving` journal without its staging folder: recovery would read that
/// as «moved» and list whatever sits at the target), then the staging folder (and its own
/// parent on another volume) and the journal folder. When the journal cannot be removed, the
/// folders stay for the recovery at the next open (it removes them by the journal). Returns
/// whether everything was given up now.
fn discard(jdir: &Path, stage_parent: &Path, stage: &Path) -> bool {
    match std::fs::remove_file(jdir.join(JOURNAL)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    let _ = std::fs::remove_dir_all(stage);
    if stage_parent != jdir {
        let _ = std::fs::remove_dir(stage_parent);
    }
    let _ = std::fs::remove_dir_all(jdir);
    true
}

/// A resolved request (both the plan and the run use it).
struct Resolved {
    st: Arc<ListState>,
    n: usize,
    dir: Arc<BsaDirectory>,
    entries: Vec<u32>,
    plan: ExtractPlan,
    /// New mod: (mods folder, name, above, at end).
    new_mod: Option<(PathBuf, String, Option<String>, bool)>,
    /// The folder that will be created.
    dest: PathBuf,
}

impl Core {
    /// The entries a selection names: `"all"`, or files and folders of the archive.
    fn selection_entries(
        &self,
        st: &ListState,
        n: usize,
        dir: &BsaDirectory,
        selection: &ExtractSelection,
    ) -> AppResult<Vec<u32>> {
        let paths = match selection {
            ExtractSelection::All(_) => return Ok((0..dir.entries.len() as u32).collect()),
            ExtractSelection::Paths { paths } => paths,
        };
        let tree = self.archive_tree(&st.items[n], dir);
        let by_path: HashMap<String, u32> = dir
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (fold_case(&dir.path(e)).into_owned(), i as u32))
            .collect();
        let mut out = Vec::new();
        for p in paths {
            let key = fold_case(p.trim().trim_matches(['\\', '/']).replace('/', "\\").as_str()).into_owned();
            if let Some(&i) = by_path.get(&key) {
                out.push(i);
            } else if let Some(node) = tree.find(p) {
                tree.entries_below(node, &mut out);
            } else {
                return Err(AppError::new(format!("В архиве нет «{p}» (список мог обновиться).")));
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// Why a new mod cannot be put into the build now (Russian): the game, MO2 or a program
    /// DXMod started runs — named, as §8 says («Сначала закройте игру (MO2, {tool}).») —, a
    /// launch is being prepared, a restore runs or waits for its repair, «Склад» works or waits,
    /// a try-on keep waits; with `started` (the instance folder and profile an extraction began
    /// in: its re-check right before the move) also a build or profile switched since. The
    /// extraction's own busy mark never counts (`ensure_not_busy` does not look at it).
    fn new_mod_refusal(&self, started: Option<(&Path, &str)>) -> Option<String> {
        let mut running: Vec<String> = Vec::new();
        if crate::launch::GAME_PROCESSES.iter().any(|n| !self.procs.pids_by_name(n).is_empty()) {
            running.push("игру".into());
        }
        if self
            .with_session(|s| Ok(s.instance.mo2_process().ok().flatten().is_some()))
            .unwrap_or(false)
        {
            running.push("MO2".into());
        }
        if self.events.game().is_busy()
            && let Some(tool) = lock(&self.tools.running)
                .clone()
                .and_then(|id| crate::tools::registry::Registry::embedded().get(&id).map(|s| s.name.clone()))
        {
            running.push(tool);
        }
        if !running.is_empty() {
            return Some(format!("Сначала закройте {}.", join_ru(&running)));
        }
        if let Err(e) = self.ensure_not_busy() {
            return Some(e.0);
        }
        if let Some((inst, profile)) = started {
            let same = self
                .with_session(|s| Ok(s.instance.dir == inst && eq_fold(&s.profile.name, profile)))
                .unwrap_or(false);
            if !same {
                return Some("Пока шла распаковка, сменилась сборка или профиль.".into());
            }
        }
        None
    }

    fn free_bytes(&self, at: &Path) -> u64 {
        if let Some(f) = *lock(&self.archives.free_space) {
            return f;
        }
        let mut p = Some(at);
        while let Some(x) = p {
            if x.exists() {
                return doryx_dedup::fsops::free_space(x).unwrap_or(0);
            }
            p = x.parent();
        }
        0
    }

    fn resolve_extract(&self, archive_id: &str, selection: &ExtractSelection, target: &ExtractTarget) -> AppResult<Resolved> {
        let (st, n) = self.resolve_archive(archive_id)?;
        let row = &st.rows[n];
        let item = &st.items[n];
        let dir = self.archive_dir(&st, n)?;
        self.archive_unchanged(item)?;
        let entries = self.selection_entries(&st, n, &dir, selection)?;
        let (inst, base, mods_dir, overwrite, profiles, downloads, game, dxmod) = self.with_session(|s| {
            let i = &s.instance;
            Ok((
                i.dir.clone(),
                i.paths.base.clone(),
                i.paths.mods.clone(),
                i.paths.overwrite.clone(),
                i.paths.profiles.clone(),
                i.paths.downloads.clone(),
                i.game.path.clone(),
                instance_data_dir(i),
            ))
        })?;
        let mut blocked: Option<String> = None;
        let mut warnings: Vec<String> = Vec::new();
        let (dest, placement, new_mod) = match target {
            ExtractTarget::NewMod { name } => {
                let requested = name.trim();
                let base = if requested.is_empty() {
                    // «.hidden.bsa» must not make a folder that every scan skips.
                    format!("{} (распаковано)", stem(&row.name).trim_start_matches('.'))
                } else {
                    requested.to_string()
                };
                let base = new_mod_name(&base).map_err(AppError::new)?;
                let name = free_name(&mods_dir, &base);
                // Directly above the archive's mod: Data's archives at the start, Overwrite's at the end.
                let (above, at_end, placement) = match (&item.mod_name, item.kind) {
                    (Some(m), _) => (Some(m.clone()), false, format!("выключен, над «{m}»")),
                    (None, doryx_core::OriginKind::Overwrite) => (None, true, "выключен, в конце списка".to_string()),
                    (None, _) => (None, false, "выключен, в начале списка".to_string()),
                };
                if let Some(why) = self.new_mod_refusal(None) {
                    blocked = Some(why);
                }
                (mods_dir.join(&name), Some(placement), Some((mods_dir.clone(), name, above, at_end)))
            }
            ExtractTarget::Folder { path } => {
                let p = PathBuf::from(path.trim());
                if path.trim().is_empty() || !p.is_absolute() || !p.is_dir() {
                    return Err(AppError::new(format!("Папка не найдена: {}", path.trim())));
                }
                let target = norm(&p);
                if inside(&target, &norm(&overwrite)) {
                    blocked = Some("В Overwrite DXMod не распаковывает: там файлы важнее всех модов, и туда пишет сама игра.".into());
                } else if [&inst, &base, &mods_dir, &profiles, &downloads, &game, &dxmod, &self.paths.data_dir]
                    .iter()
                    .any(|x| inside(&target, &norm(x)))
                {
                    blocked = Some("Эта папка внутри сборки. Выберите «В новый мод» или папку вне сборки.".into());
                }
                let when = chrono::Local::now().format("%d.%m.%Y %H-%M");
                let sub = free_name(&p, &format!("{} (распаковано {when})", stem(&row.name)));
                (p.join(sub), None, None)
            }
        };
        if row.format == ArchiveFormat::Ba2 {
            blocked = Some("Это архив Fallout 4/Starfield (BA2) — DXMod его не распаковывает.".into());
        }
        if entries.is_empty() {
            blocked.get_or_insert_with(|| "Нечего распаковывать: в выбранном нет файлов.".into());
        }
        if lock(&self.archives.busy).is_some() {
            blocked.get_or_insert_with(|| "Уже идёт проверка или распаковка архива. Дождитесь её или остановите.".into());
        }
        let unpacked = unpacked_total(&item.path, &dir, &entries).map_err(|e| AppError::new(format!("Архив не открывается: {e}")))?;
        let free = self.free_bytes(&dest);
        if blocked.is_none() && unpacked.saturating_add(SPARE) > free {
            let vol = volume(&dest).to_uppercase();
            blocked = Some(format!(
                "Мало места на диске {vol}: нужно {} ГБ, свободно {} ГБ.",
                gb(unpacked.saturating_add(SPARE)),
                gb(free)
            ));
        }
        // Facts for the dialog.
        let t = &st.tree;
        let mut already_loose = 0u64;
        let mut long = 0u64;
        let mut bad = 0u64;
        let mut seen = std::collections::HashSet::new();
        let mut dups = 0u64;
        let dest_len = dest.to_string_lossy().chars().count();
        for &i in &entries {
            let Some(e) = dir.entries.get(i as usize) else { continue };
            let p = dir.path(e);
            if safe_rel_path(&p).is_err() {
                bad += 1;
                continue;
            }
            if !seen.insert(fold_case(&p).into_owned()) {
                dups += 1;
            }
            if dest_len + 1 + p.chars().count() >= doryx_insight::bsa::extract::GAME_MAX_PATH {
                long += 1;
            }
            if new_mod.is_some()
                && let Some(f) = t.find_file(&p)
                && !t.loose(f).0.is_empty()
            {
                already_loose += 1;
            }
        }
        if already_loose > 0 {
            warnings.push(format!(
                "{already_loose} из этих файлов уже есть свободными в других модах — если включить новый мод, победителя решит место модов в списке."
            ));
        }
        if long > 0 {
            warnings.push(format!(
                "{} путь длиннее 260 символов — игра и многие программы могут не прочитать такие файлы.",
                crate::ru::count(long as usize, ["файл получит", "файла получат", "файлов получат"])
            ));
        }
        if bad > 0 {
            warnings.push(format!(
                "{} с недопустимыми для Windows именами {}.",
                crate::ru::count(bad as usize, ["файл", "файла", "файлов"]),
                crate::ru::plural(bad as usize, ["будет пропущен", "будут пропущены", "будут пропущены"])
            ));
        }
        if dups > 0 {
            warnings.push(format!(
                "{} от других только регистром букв — распакуется один из них.",
                crate::ru::count(dups as usize, ["файл отличается", "файла отличаются", "файлов отличаются"])
            ));
        }
        if row.state == ArchiveState::OtherGame && row.format == ArchiveFormat::Bsa {
            warnings.push("Архив другой версии игры: распакованные модели и текстуры могут не подойти Skyrim SE.".into());
        }
        let plan = ExtractPlan {
            archive_id: archive_id.to_string(),
            files: entries.len() as u64,
            unpacked_bytes: unpacked,
            target: target.clone(),
            resolved_path: dest.display().to_string(),
            placement,
            already_loose,
            free_bytes: free,
            blocked,
            warnings,
        };
        Ok(Resolved { st, n, dir, entries, plan, new_mod, dest })
    }

    /// `planExtract`: counts, sizes, the folder that will be created, placement, refusals.
    /// Never writes.
    pub fn plan_extract(&self, archive_id: &str, selection: &ExtractSelection, target: &ExtractTarget) -> AppResult<ExtractPlan> {
        Ok(self.resolve_extract(archive_id, selection, target)?.plan)
    }

    /// `extractArchive` (the click is the consent): the task `archive-extract`.
    pub fn extract_archive(&self, archive_id: &str, selection: &ExtractSelection, target: &ExtractTarget) -> AppResult<ExtractResult> {
        // One timeline event for the new mod (created before any session lock is taken).
        let mut op = matches!(target, ExtractTarget::NewMod { .. }).then(|| self.timeline_op(TimelineEventKind::Install));
        let r = self.resolve_extract(archive_id, selection, target)?;
        if let Some(b) = &r.plan.blocked {
            return Err(AppError::new(b.clone()));
        }
        // A new mod marks itself so launches, restores, «Склад», installs, hunts, try-ons and
        // profile switches wait for it (`archives_writes_allowed`).
        let _busy = self.archives_begin(if r.new_mod.is_some() { BUSY_NEW_MOD } else { "extract" })?;
        let row = r.st.rows[r.n].clone();
        let item = r.st.items[r.n].clone();
        let task = self
            .events
            .task_with_outcome(TASK_EXTRACT, &format!("Распаковка «{}»", row.name), TaskOutcome::Failed)
            .cancelled_by(&self.archives.cancel);
        let hooks = lock(&self.archives.hooks).clone();
        let t0 = Instant::now();
        let total = r.plan.unpacked_bytes.max(1);
        let n_files = r.entries.len();
        let shown = Mutex::new(Instant::now() - std::time::Duration::from_secs(1));
        // The folder files go to (the hook's view; the staging folder for a new mod).
        let root = Mutex::new(r.dest.clone());
        let progress = |files: u64, bytes: u64| {
            if let Some(h) = &hooks.progress {
                let at = lock(&root).clone();
                h(files, &at);
            }
            let mut s = lock(&shown);
            if s.elapsed().as_millis() >= 500 {
                *s = Instant::now();
                drop(s);
                task.progress(
                    Some(bytes as f64 / total as f64),
                    Some(format!(
                        "Распаковано {files} из {n_files} файлов · {} из {}",
                        size_ru(bytes),
                        size_ru(r.plan.unpacked_bytes)
                    )),
                );
            }
        };
        let threads = std::thread::available_parallelism().map_or(4, |x| x.get()).clamp(4, 8);
        let skipped_of = |rep: &doryx_insight::bsa::extract::ExtractReport| -> Vec<SkippedFile> {
            rep.skipped
                .iter()
                .map(|(p, why)| SkippedFile { path: p.clone(), reason: why.clone() })
                .collect()
        };
        match &r.new_mod {
            None => {
                // A folder outside the build: a new subfolder, files straight into it.
                std::fs::create_dir(&r.dest)
                    .map_err(|e| AppError::new(format!("Не удалось создать папку {}: {e}", r.dest.display())))?;
                let rep = extract(&ExtractRequest {
                    archive: &item.path,
                    dir: &r.dir,
                    entries: &r.entries,
                    dest: &r.dest,
                    threads,
                    cancel: &self.archives.cancel,
                    progress: &progress,
                });
                if rep.cancelled || rep.fatal.is_some() {
                    // The run's files, then the folders it made up front (all inside its own new
                    // subfolder, which goes too when nothing else landed there).
                    remove_created(&r.dest, &rep.created);
                    remove_empty_tree(&r.dest);
                    if let Some(f) = rep.fatal {
                        return Err(AppError::new(format!("Распаковка прервана: {f}. Распакованное убрано.")));
                    }
                    return Ok(ExtractResult {
                        files: 0,
                        bytes: 0,
                        ms: t0.elapsed().as_millis() as u64,
                        path: r.dest.display().to_string(),
                        mod_id: None,
                        skipped: Vec::new(),
                        cancelled: true,
                        message: "Распаковка остановлена — DXMod убрал то, что успел распаковать.".into(),
                    });
                }
                let res = self.extract_result(&rep, t0, &r.dest, None, skipped_of(&rep));
                task.set_final_detail(Some(res.message.clone()));
                task.set_outcome(Some(TaskOutcome::Done));
                self.log(&format!("archives: extracted {} files of {} to {}", rep.files, item.path.display(), r.dest.display()));
                Ok(res)
            }
            Some((mods_dir, name, above, at_end)) => {
                let (dxmod, profile, inst_dir) = self.with_session(|s| {
                    Ok((instance_data_dir(&s.instance), s.profile.name.clone(), s.instance.dir.clone()))
                })?;
                let id = new_id();
                let jdir = journal_dir(&dxmod, &id);
                // Same volume: build next to the journal; else inside the mods folder (one rename).
                let stage_parent = if volume(&jdir) == volume(mods_dir) {
                    jdir.clone()
                } else {
                    mods_dir.join(format!(".dxmod-{PREFIX}{id}"))
                };
                let stage = stage_parent.join(name);
                std::fs::create_dir_all(&jdir).map_err(|e| AppError::new(format!("Не удалось создать {}: {e}", jdir.display())))?;
                let mut j = Journal {
                    id: id.clone(),
                    phase: Phase::Writing,
                    profile,
                    name: name.clone(),
                    stage: stage.clone(),
                    target: r.dest.clone(),
                    above: above.clone(),
                    at_end: *at_end,
                    archive: row.name.clone(),
                    created: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
                };
                let first = if hooks.journal_fails {
                    Err(AppError::new("Не удалось записать журнал распаковки: (тест)"))
                } else {
                    write_journal(&jdir, &j)
                };
                if let Err(e) = first {
                    // Only our new folder (a temporary file at most): an `extract-<id>` without a
                    // journal would stay forever, since the recovery leaves such folders alone.
                    let _ = std::fs::remove_dir_all(&jdir);
                    return Err(e);
                }
                let cleanup = || {
                    if !discard(&jdir, &stage_parent, &stage) {
                        self.log(&format!(
                            "archives: journal {} not removed; the open cleans up",
                            jdir.join(JOURNAL).display()
                        ));
                    }
                };
                if let Err(e) = std::fs::create_dir_all(&stage) {
                    cleanup();
                    return Err(AppError::new(format!("Не удалось создать {}: {e}", stage.display())));
                }
                *lock(&root) = stage.clone();
                let rep = extract(&ExtractRequest {
                    archive: &item.path,
                    dir: &r.dir,
                    entries: &r.entries,
                    dest: &stage,
                    threads,
                    cancel: &self.archives.cancel,
                    progress: &progress,
                });
                if hooks.cut_after == Some("writing") {
                    if let Some(o) = op.take() {
                        o.abandon_if_test();
                    }
                    return Err(AppError::new("simulated power cut after writing"));
                }
                if rep.cancelled || rep.fatal.is_some() {
                    cleanup();
                    if let Some(f) = rep.fatal {
                        return Err(AppError::new(format!("Распаковка прервана: {f}. В папке модов ничего не появилось.")));
                    }
                    return Ok(ExtractResult {
                        files: 0,
                        bytes: 0,
                        ms: t0.elapsed().as_millis() as u64,
                        path: r.dest.display().to_string(),
                        mod_id: None,
                        skipped: Vec::new(),
                        cancelled: true,
                        message: "Распаковка остановлена — в папке модов ничего не появилось.".into(),
                    });
                }
                let meta = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(stage.join("meta.ini"))
                    .and_then(|mut f| {
                        use std::io::Write;
                        f.write_all(crate::tools::overwrites::empty_mod_meta_ini().as_bytes())?;
                        f.sync_all()
                    });
                if let Err(e) = meta {
                    // An archive with its own meta.ini at the root: keep it (it is the archive's).
                    if e.kind() != std::io::ErrorKind::AlreadyExists {
                        cleanup();
                        return Err(AppError::new(format!("Не удалось записать meta.ini: {e}")));
                    }
                }
                // The commit point: one rename into mods\. What may have started while the files
                // were written (a launch, a restore, «Склад», MO2…) refuses it, and so does a
                // folder of that name that appeared meanwhile: the rename never replaces one, and
                // a `moving` journal must never name a target that is not ours.
                task.progress(Some(0.99), Some("Новый мод — в папку модов".into()));
                let refusal = self.new_mod_refusal(Some((&inst_dir, &j.profile))).or_else(|| {
                    r.dest
                        .symlink_metadata()
                        .is_ok()
                        .then(|| format!("Пока шла распаковка, в папке модов появилась папка «{}».", j.name))
                });
                if let Some(why) = refusal {
                    cleanup();
                    self.log(&format!("archives: extraction into {} given up before the move: {why}", r.dest.display()));
                    return Err(AppError::new(format!(
                        "{why} Распаковка отменена — в папке модов ничего не появилось."
                    )));
                }
                j.phase = Phase::Moving;
                if let Err(e) = write_journal(&jdir, &j) {
                    cleanup();
                    return Err(e);
                }
                if hooks.cut_after == Some("moving") {
                    if let Some(o) = op.take() {
                        o.abandon_if_test();
                    }
                    return Err(AppError::new("simulated power cut before the rename"));
                }
                if let Err(e) = crate::timeline::store::durable_rename_dir(&stage, &r.dest) {
                    if stage.exists() {
                        cleanup();
                        return Err(AppError::new(format!(
                            "Не удалось перенести мод в папку модов: {e}. В папке модов ничего не появилось."
                        )));
                    }
                    // Gone from staging although the rename reported an error: the journal stays
                    // at `moving` and the open decides by where the folder is.
                    return Err(AppError::new(format!(
                        "Не удалось перенести мод в папку модов: {e}. DXMod проверит это при следующем открытии сборки."
                    )));
                }
                if hooks.cut_after == Some("renamed") {
                    if let Some(o) = op.take() {
                        o.abandon_if_test();
                    }
                    return Err(AppError::new("simulated power cut after the rename"));
                }
                j.phase = Phase::Moved;
                if write_journal(&jdir, &j).is_err() {
                    self.log("archives: journal not updated after the move; the open repairs it");
                }
                if stage_parent != jdir {
                    let _ = std::fs::remove_dir(&stage_parent);
                }
                if hooks.cut_after == Some("moved") {
                    if let Some(o) = op.take() {
                        o.abandon_if_test();
                    }
                    return Err(AppError::new("simulated power cut after the move"));
                }
                // The list: disabled, directly above the archive's mod.
                let mod_id = match self.list_new_mod(&j) {
                    Ok(id) => id,
                    Err(e) => {
                        return Err(AppError::new(format!(
                            "Мод «{}» создан в папке модов, но список модов не обновлён: {e}. DXMod добавит его в список при следующем открытии сборки.",
                            j.name
                        )));
                    }
                };
                j.phase = Phase::Listed;
                let _ = write_journal(&jdir, &j);
                if hooks.cut_after == Some("listed") {
                    if let Some(o) = op.take() {
                        o.abandon_if_test();
                    }
                    return Err(AppError::new("simulated power cut after the list"));
                }
                let _ = std::fs::remove_dir_all(&jdir);
                if let Some(o) = op.as_mut() {
                    o.always();
                    o.set_title(format!("Распакован архив «{}» в мод «{}» (выключен)", row.name, j.name));
                }
                drop(op);
                self.after_list_change(&j.profile, &j.name);
                let res = self.extract_result(&rep, t0, &r.dest, mod_id, skipped_of(&rep));
                task.set_final_detail(Some(res.message.clone()));
                task.set_outcome(Some(TaskOutcome::Done));
                self.log(&format!(
                    "archives: extracted {} files of {} into the new mod {} (disabled)",
                    rep.files,
                    item.path.display(),
                    r.dest.display()
                ));
                Ok(res)
            }
        }
    }

    fn extract_result(
        &self,
        rep: &doryx_insight::bsa::extract::ExtractReport,
        t0: Instant,
        dest: &Path,
        mod_id: Option<u32>,
        skipped: Vec<SkippedFile>,
    ) -> ExtractResult {
        let ms = t0.elapsed().as_millis() as u64;
        let mut message = format!(
            "Распаковано {}, {} за {} с.",
            crate::ru::count(rep.files as usize, ["файл", "файла", "файлов"]),
            size_ru(rep.bytes),
            format!("{:.1}", ms as f64 / 1000.0).replace('.', ",")
        );
        if rep.skipped_total > 0
            && let Some((_, why)) = rep.skipped.first()
        {
            message.push_str(&format!(" Пропущено {}: {why}.", rep.skipped_total));
        }
        if rep.long_paths > 0 {
            message.push_str(&format!(
                " У {} путь длиннее 260 символов — игра и многие программы могут не прочитать такие файлы.",
                crate::ru::count(rep.long_paths as usize, ["файла", "файлов", "файлов"])
            ));
        }
        ExtractResult {
            files: rep.files,
            bytes: rep.bytes,
            ms,
            path: dest.display().to_string(),
            mod_id,
            skipped,
            cancelled: false,
            message,
        }
    }

    /// Announces a changed list (mods, index, smart sort).
    fn after_list_change(&self, profile: &str, name: &str) {
        self.events.mods_changed();
        if let Some(core) = self.me.upgrade() {
            core.request_rebuild();
            core.sort_list_changed();
        }
        if let Ok(inst) = self.with_session(|s| Ok(s.instance.dir.clone())) {
            self.sort_note_installed(&inst, profile, &[name.to_string()], &[]);
        }
    }

    /// Puts the journal's mod into the ACTIVE profile's `modlist.txt` (it must be the journal's
    /// profile: the backup, the «Машина времени» event and the reloaded session all belong to
    /// the active one), disabled, directly above `above` (or at the start / the end), after a
    /// profile backup. Returns its `ModRow.id`; nothing new when it is listed already.
    fn list_new_mod(&self, j: &Journal) -> AppResult<Option<u32>> {
        // A launch, a restore or «Склад» may have started while the files were written.
        self.ensure_not_busy()?;
        let _guard = self.begin_list_write()?;
        self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            if !eq_fold(&s.profile.name, &j.profile) {
                return Err(AppError::new(format!(
                    "Сейчас открыт профиль «{}», а мод распакован для профиля «{}» — DXMod добавит его в список, когда тот профиль откроют.",
                    s.profile.name, j.profile
                )));
            }
            let mut mods = s.profile.mods.clone();
            if mods.iter().any(|m| eq_fold(&m.name, &j.name) && m.in_modlist) {
                return Ok(s.ids.get(&j.name));
            }
            self.backup_profile_strict(s, crate::backup::reason::INSTALL)?;
            mods.retain(|m| !eq_fold(&m.name, &j.name));
            let end = mods.iter().position(|m| m.kind == ModKind::Backup).unwrap_or(mods.len());
            let at = match &j.above {
                Some(a) => mods.iter().position(|m| eq_fold(&m.name, a)).unwrap_or(end),
                None if j.at_end => end,
                None => 0,
            };
            let mut entry = crate::tryon::place::entry_of(&j.name, &j.target, at as u32);
            entry.enabled = false;
            mods.insert(at, entry);
            for (i, m) in mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            s.instance.write_modlist(&j.profile, &mods)?;
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            s.generation += 1;
            s.rebuild_plugins();
            s.ids.assign(&j.name);
            s.quick.insert(fold_case(&j.name).into_owned(), crate::install::quick_info(&j.target));
            s.sizes_done = false;
            Ok(s.ids.get(&j.name))
        })
    }

    /// At open (and when a profile is opened): finishes or undoes extractions a power cut
    /// interrupted (see the module docs).
    pub(crate) fn archives_recover_instance(&self) {
        let Ok((dxmod, mods_dir, active)) = self.with_session(|s| {
            Ok((instance_data_dir(&s.instance), s.instance.paths.mods.clone(), s.profile.name.clone()))
        }) else {
            return;
        };
        let mods_norm = norm(&mods_dir);
        let Ok(rd) = std::fs::read_dir(dxmod.join(STAGING_DIR)) else { return };
        for e in rd.flatten() {
            let dname = e.file_name().to_string_lossy().into_owned();
            let Some(id) = dname.strip_prefix(PREFIX) else { continue };
            let jdir = e.path();
            let Some(j) = std::fs::read(jdir.join(JOURNAL))
                .ok()
                .and_then(|d| serde_json::from_slice::<Journal>(&d).ok())
            else {
                self.log(&format!("archives: {} has no readable journal; left alone", jdir.display()));
                continue;
            };
            // Only the journal's own folders: the stage named after the mod, inside the journal
            // folder or `<mods>\.dxmod-extract-<id>`; the target named after the mod, directly in
            // the CURRENT mods folder.
            let names_ok = j.id == id
                && j.stage.file_name().is_some_and(|n| n.to_string_lossy() == j.name)
                && j.target.file_name().is_some_and(|n| n.to_string_lossy() == j.name);
            let other_volume = format!(".dxmod-{PREFIX}{id}");
            let stage_parent = j.stage.parent().map(Path::to_path_buf);
            let stage_ok = stage_parent.as_deref().is_some_and(|p| {
                norm(p) == norm(&jdir)
                    || (p.file_name().is_some_and(|n| n.to_string_lossy() == other_volume)
                        && p.parent().is_some_and(|m| norm(m) == mods_norm))
            });
            let target_ok = j.target.parent().is_some_and(|p| norm(p) == mods_norm);
            if !(names_ok && stage_ok && target_ok) {
                self.log(&format!("archives: journal {} does not match its folders; left alone", jdir.display()));
                continue;
            }
            let drop_stage = || {
                let _ = std::fs::remove_dir_all(&j.stage);
                if let Some(p) = &stage_parent
                    && p.file_name().is_some_and(|n| n.to_string_lossy() == other_volume)
                {
                    let _ = std::fs::remove_dir(p);
                }
            };
            let moved = match j.phase {
                Phase::Writing => false,
                // The journal is removed before the staging folder whenever an extraction is
                // given up, so «staging gone, target there» means the rename happened.
                Phase::Moving => !j.stage.exists() && j.target.is_dir(),
                Phase::Moved | Phase::Listed => true,
            };
            if !moved {
                drop_stage();
                let _ = std::fs::remove_dir_all(&jdir);
                self.log(&format!("archives: interrupted extraction {id} removed (nothing reached mods)"));
                continue;
            }
            if j.phase != Phase::Listed && !eq_fold(&j.profile, &active) {
                let exists = self.with_session(|s| Ok(s.instance.profile_dir(&j.profile).is_dir())).unwrap_or(true);
                if exists {
                    // Listed when that profile is opened (its backup and timeline event).
                    self.log(&format!(
                        "archives: interrupted extraction {id}: «{}» waits for the profile «{}» to be opened",
                        j.name, j.profile
                    ));
                    continue;
                }
                // The profile is gone: the folder stays in mods\ unlisted (MO2 shows it at the
                // end of a list), the journal goes.
                drop_stage();
                let _ = std::fs::remove_dir_all(&jdir);
                self.log(&format!(
                    "archives: interrupted extraction {id}: the profile «{}» is gone; «{}» left unlisted in mods",
                    j.profile, j.name
                ));
                continue;
            }
            if j.phase != Phase::Listed {
                let mut op = self.timeline_op(TimelineEventKind::Install);
                match self.list_new_mod(&j) {
                    Ok(_) => {
                        op.always();
                        op.set_title(format!(
                            "Распакован архив «{}» в мод «{}» (выключен; доведено после сбоя)",
                            j.archive, j.name
                        ));
                        drop(op);
                        self.after_list_change(&j.profile, &j.name);
                        self.log(&format!("archives: interrupted extraction {id}: «{}» added to the list", j.name));
                    }
                    Err(e) => {
                        self.log(&format!("archives: interrupted extraction {id} not finished yet: {e}"));
                        continue;
                    }
                }
            }
            drop_stage();
            let _ = std::fs::remove_dir_all(&jdir);
        }
    }
}

/// The `abandon` of a timeline operation in a test (a simulated cut records nothing); a plain
/// drop elsewhere.
trait AbandonIfTest {
    fn abandon_if_test(self);
}

impl AbandonIfTest for crate::timeline::TimelineOp<'_> {
    fn abandon_if_test(self) {
        #[cfg(test)]
        self.abandon();
        #[cfg(not(test))]
        drop(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lab(tag: &str) -> PathBuf {
        // Next to the other scratch folders of the tests (on the build volume).
        let d = PathBuf::from(env!("DXMOD_HELPERS_DIR"))
            .join("..")
            .join("..")
            .join("dxmod-tests")
            .join(format!("extract-unit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The journal goes first; when it cannot go, the staging folder stays for the recovery
    /// (never a `moving` journal without its staging folder).
    #[test]
    fn discard_removes_the_journal_first() {
        let d = lab("discard");
        let jdir = d.join("extract-1");
        let stage = jdir.join("Mod");
        std::fs::create_dir_all(stage.join("textures")).unwrap();
        std::fs::write(stage.join(r"textures\a.dds"), b"x").unwrap();
        std::fs::write(jdir.join(JOURNAL), b"{}").unwrap();
        assert!(discard(&jdir, &jdir, &stage));
        assert!(!jdir.exists());
        // Another volume: the stage's own parent goes too.
        let jdir = d.join("extract-2");
        let parent = d.join(".dxmod-extract-2");
        let stage = parent.join("Mod");
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::create_dir_all(&jdir).unwrap();
        std::fs::write(jdir.join(JOURNAL), b"{}").unwrap();
        assert!(discard(&jdir, &parent, &stage));
        assert!(!jdir.exists() && !parent.exists());
        // The journal cannot be removed (here: it is a folder): nothing else is touched.
        let jdir = d.join("extract-3");
        let stage = jdir.join("Mod");
        std::fs::create_dir_all(jdir.join(JOURNAL)).unwrap();
        std::fs::create_dir_all(&stage).unwrap();
        assert!(!discard(&jdir, &jdir, &stage));
        assert!(stage.is_dir() && jdir.join(JOURNAL).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn new_mod_names() {
        assert_eq!(new_mod_name("  Sky  (распаковано). ").unwrap(), "Sky (распаковано)");
        for bad in [".hidden", ".dxmod-extract-1", "Textures_separator", "x_SEPARATOR", "a/b", r"a\b", "CON", "COM¹", "conin$", "Overwrite", "  ", "a:b"] {
            assert!(new_mod_name(bad).is_err(), "{bad:?}");
        }
        assert!(new_mod_name(".x").unwrap_err().contains("точки"));
        assert!(new_mod_name("Sky_separator").unwrap_err().contains("_separator"));
        assert!(new_mod_name(&"я".repeat(201)).is_err());
        assert!(new_mod_name("a.separator").is_ok() && new_mod_name("Mod.v2").is_ok());
        assert_eq!(join_ru(&["игру".into()]), "игру");
        assert_eq!(join_ru(&["игру".into(), "MO2".into()]), "игру и MO2");
        assert_eq!(join_ru(&["игру".into(), "MO2".into(), "xEdit".into()]), "игру, MO2 и xEdit");
    }
}
