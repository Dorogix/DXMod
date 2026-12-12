//! `runTool`: the tool starts through the VFS like the game (busy state, profile flush, Root,
//! the mapping with its output mod as MO2's «create files in mod»), DXMod waits for its whole
//! process tree, then:
//!
//! - `folder` tools (TexGen, DynDOLOD, xLODGen) wrote into `<instance>\dxmod\tool-output\<id>`
//!   (their `-o:`): the files are moved into the output mod (or overwrite); a file they replace
//!   goes to `<instance>\dxmod\replaced\<mod> <time>\…` first, nothing is deleted;
//! - the output mod (or overwrite) is compared with its state before the run: new and changed
//!   files;
//! - the profile is read again (mods, plugins), the conflict index and the preflight scan run
//!   again, `lastRun` is kept in `<instance>\dxmod\tools.json`, `tools` is announced.
//!
//! Before the run, Synthesis profiles without a Data folder override get the build's Data
//! folder (only an empty value is filled; `PipelineSettings.json` is backed up first), and
//! DXMod's portable .NET SDK (`<instance>\tools\dotnet`) goes first on `PATH`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use doryx_core::Executable as CoreExecutable;
use doryx_core::text::{eq_fold, fold_case};
use serde_json::Value;

use super::detect::{self, Detected};
use super::guard::{self, BackupManifest, Hit, Watched};
use super::registry::{Registry, ToolSpec};
use super::store::{LastRun, ToolsFile};
use super::{ChangedFile, ToolRunResult};
use crate::error::{AppError, AppResult};
use crate::launch::{LaunchExit, ToolLaunch, strip_prefix_ci};
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};

/// (size, modified) of a file.
type Stamp = (u64, Option<SystemTime>);

/// Every file below `dir`: folded relative path → (original relative path, stamp).
pub fn snapshot_files(dir: &Path) -> HashMap<String, (String, Stamp)> {
    let mut out = HashMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file()
                && let Ok(rel) = p.strip_prefix(dir)
            {
                let m = e.metadata().ok();
                let rel = rel.display().to_string();
                out.insert(
                    fold_case(&rel).into_owned(),
                    (rel, (m.as_ref().map_or(0, |m| m.len()), m.and_then(|m| m.modified().ok()))),
                );
            }
        }
    }
    out
}

/// (new, changed) files of `after` compared with `before` (original relative paths).
pub fn diff_files(
    before: &HashMap<String, (String, Stamp)>,
    after: &HashMap<String, (String, Stamp)>,
) -> (Vec<String>, Vec<String>) {
    let mut new = Vec::new();
    let mut changed = Vec::new();
    for (k, (rel, st)) in after {
        match before.get(k) {
            None => new.push(rel.clone()),
            Some((_, old)) if old != st => changed.push(rel.clone()),
            Some(_) => {}
        }
    }
    new.sort();
    changed.sort();
    (new, changed)
}

fn stamp_now() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

/// Whether two files have the same bytes (sizes first, then 1 MB blocks).
fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = match fa.read(&mut x) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return true;
        }
        if fb.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
}

/// What [`merge_into`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub moved: usize,
    /// Files of `to` replaced by different ones (relative paths).
    pub replaced: Vec<String>,
}

/// Moves every file of `from` into `to` (folders created); a file of `to` that is replaced by a
/// different one is moved to `backup` first; an identical one is left as it is.
pub fn merge_into(from: &Path, to: &Path, backup: &Path) -> AppResult<Merged> {
    let files = snapshot_files(from);
    let mut out = Merged::default();
    let mut rels: Vec<&String> = files.values().map(|(r, _)| r).collect();
    rels.sort();
    for rel in rels {
        let src = from.join(rel);
        let dest = to.join(rel);
        if dest.is_file() {
            if same_content(&src, &dest) {
                let _ = std::fs::remove_file(&src);
                continue;
            }
            let keep = backup.join(rel);
            if let Some(p) = keep.parent() {
                std::fs::create_dir_all(p).map_err(|e| io_err(p, &e))?;
            }
            move_file(&dest, &keep)?;
            out.replaced.push(rel.clone());
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(|e| io_err(p, &e))?;
        }
        move_file(&src, &dest)?;
        out.moved += 1;
    }
    remove_empty_dirs(from);
    Ok(out)
}

/// Moves a file or folder (a rename, else a copy that is removed only once it is complete).
fn move_entry(src: &Path, dest: &Path) -> AppResult<()> {
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    if src.is_dir() {
        std::fs::create_dir_all(dest).map_err(|e| io_err(dest, &e))?;
        for e in std::fs::read_dir(src).map_err(|e| io_err(src, &e))?.flatten() {
            move_entry(&e.path(), &dest.join(e.file_name()))?;
        }
        std::fs::remove_dir(src).map_err(|e| io_err(src, &e))
    } else {
        move_file(src, dest)
    }
}

/// Moves everything of `dir` except its `meta.ini` into `to` (created). `None` when there was
/// nothing to move.
pub fn move_aside(dir: &Path, to: &Path) -> AppResult<Option<PathBuf>> {
    let entries: Vec<_> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.flatten().filter(|e| !e.file_name().to_string_lossy().eq_ignore_ascii_case("meta.ini")).collect(),
        Err(_) => return Ok(None),
    };
    if entries.is_empty() {
        return Ok(None);
    }
    std::fs::create_dir_all(to).map_err(|e| io_err(to, &e))?;
    for e in entries {
        move_entry(&e.path(), &to.join(e.file_name()))?;
    }
    Ok(Some(to.to_path_buf()))
}

/// Puts what [`move_aside`] moved back into `dir` and removes the emptied folder.
pub fn restore_previous(from: &Path, dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dir).map_err(|e| io_err(dir, &e))?;
    for e in std::fs::read_dir(from).map_err(|e| io_err(from, &e))?.flatten() {
        let dest = dir.join(e.file_name());
        if dest.exists() {
            continue; // never over a file the tool wrote meanwhile; it stays in `from`
        }
        move_entry(&e.path(), &dest)?;
    }
    let _ = std::fs::remove_dir(from);
    Ok(())
}

/// Where a failed run's files written straight into the output mod go (inside its failed folder).
pub const WRITTEN_INTO_MOD: &str = "written into the mod";

/// Whether a run counts as failed: a crash, a non-zero or an unreadable exit code.
pub fn run_failed(exit_code: Option<i64>, crashed: bool) -> bool {
    crashed || exit_code != Some(0)
}

/// A `folder` tool that failed: its partial output must not replace a working one. What it
/// wrote (the staging folder, and in an output mod — emptied before the run — anything besides
/// `meta.ini`) goes to `failed`, then the previous output comes back. Returns the number of
/// files set aside.
pub fn set_aside_failed(
    staging: &Path,
    target: &Path,
    is_mod: bool,
    previous: Option<&Path>,
    failed: &Path,
) -> AppResult<usize> {
    let mut n = 0;
    let staged = snapshot_files(staging).len();
    if std::fs::read_dir(staging).is_ok_and(|mut r| r.next().is_some()) {
        std::fs::create_dir_all(failed).map_err(|e| io_err(failed, &e))?;
        for e in std::fs::read_dir(staging).map_err(|e| io_err(staging, &e))?.flatten() {
            move_entry(&e.path(), &failed.join(e.file_name()))?;
        }
        n += staged;
    }
    if is_mod {
        let direct = snapshot_files(target)
            .values()
            .filter(|(r, _)| !r.eq_ignore_ascii_case("meta.ini"))
            .count();
        if direct > 0 {
            move_aside(target, &failed.join(WRITTEN_INTO_MOD))?;
            n += direct;
        }
    }
    if let Some(p) = previous {
        restore_previous(p, target)?;
    }
    Ok(n)
}

/// [`set_aside_failed`]; when it stops partway (a locked file, say), the previous output is
/// brought back anyway. `Err` carries the error and, when the previous output could not come
/// back whole, the folder that still holds it (or part of it).
pub fn settle_failed(
    staging: &Path,
    target: &Path,
    is_mod: bool,
    previous: Option<&Path>,
    failed: &Path,
) -> Result<usize, (AppError, Option<PathBuf>)> {
    set_aside_failed(staging, target, is_mod, previous, failed).map_err(|e| {
        let left = previous.and_then(|p| {
            // `restore_previous` removes the folder once everything is back.
            let _ = restore_previous(p, target);
            p.exists().then(|| p.to_path_buf())
        });
        (e, left)
    })
}

/// After a failed run into overwrite (no output mod; overwrite is never emptied before a run):
/// what changed there since `before`, the snapshot taken when the run started.
pub fn overwrite_after_failure(before: &HashMap<String, (String, Stamp)>, dir: &Path) -> String {
    let after = snapshot_files(dir);
    let (new, changed) = diff_files(before, &after);
    let mut removed: Vec<&String> = before.iter().filter(|(k, _)| !after.contains_key(*k)).map(|(_, (r, _))| r).collect();
    removed.sort();
    if new.is_empty() && changed.is_empty() && removed.is_empty() {
        return "Overwrite не изменён.".to_string();
    }
    let all: Vec<&String> = new.iter().chain(&changed).chain(removed).collect();
    let list = all.iter().take(3).map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
    let more = if all.len() > 3 { " и другие" } else { "" };
    format!(
        "В Overwrite за время запуска появились, изменились или пропали файлы ({}): {list}{more}; DXMod их не трогал.",
        all.len()
    )
}

/// How a run ended, for a message (`None`: a normal end).
pub fn exit_text(name: &str, exit_code: Option<i64>, crashed: bool) -> Option<String> {
    match (crashed, exit_code) {
        (true, _) => Some(format!("{name} завершился аварийно")),
        (false, Some(0)) => None,
        (false, Some(c)) => Some(format!("{name} завершился с кодом {c}")),
        (false, None) => Some(format!("{name}: код выхода прочитать не удалось")),
    }
}

/// Before a `folder` tool runs: a non-empty `staging` (an earlier run that never reached the
/// output) and `<id>-old …` folders next to it go to `replaced`. Returns where they went.
pub fn sweep_staging(staging: &Path, replaced: &Path, id: &str) -> AppResult<Vec<PathBuf>> {
    let mut moved = Vec::new();
    let mut take = |src: PathBuf| -> AppResult<()> {
        let name = format!(
            "{id} output {} {}",
            stamp_now(),
            src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        );
        let dest = crate::tools::install::free_dir(&replaced.join(name));
        std::fs::create_dir_all(replaced).map_err(|e| io_err(replaced, &e))?;
        move_entry(&src, &dest)?;
        moved.push(dest);
        Ok(())
    };
    if std::fs::read_dir(staging).is_ok_and(|mut r| r.next().is_some()) {
        take(staging.to_path_buf())?;
    }
    if let Some(parent) = staging.parent()
        && let Ok(rd) = std::fs::read_dir(parent)
    {
        let prefix = format!("{id}-old ");
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) && e.path().is_dir() {
                take(e.path())?;
            }
        }
    }
    Ok(moved)
}

fn io_err(p: &Path, e: &std::io::Error) -> AppError {
    AppError::new(format!("Не удалось записать {}: {e}", p.display()))
}

fn move_file(src: &Path, dest: &Path) -> AppResult<()> {
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dest).map_err(|e| io_err(dest, &e))?;
    std::fs::remove_file(src).map_err(|e| io_err(src, &e))?;
    Ok(())
}

fn remove_empty_dirs(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_dirs(&e.path());
                let _ = std::fs::remove_dir(e.path());
            }
        }
    }
}

/// Copies a tool's settings file into `<instance>\dxmod\backups\tools\<time> <id>\`.
pub(crate) fn backup_tool_file(dxmod: &Path, id: &str, file: &Path) -> AppResult<PathBuf> {
    let dir = dxmod.join("backups").join("tools").join(format!("{} {id}", stamp_now()));
    std::fs::create_dir_all(&dir).map_err(|e| io_err(&dir, &e))?;
    let dest = dir.join(file.file_name().unwrap_or_default());
    // Flushed: the settings file is replaced right after, a power cut must not cost both.
    let copy = |from: &Path, to: &Path| -> std::io::Result<()> {
        let mut src = std::fs::File::open(from)?;
        let mut dst = std::fs::File::create(to)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.sync_all()
    };
    copy(file, &dest).map_err(|e| {
        AppError::new(format!(
            "Не удалось сохранить копию {} в {}: {e}. Настройки не изменены.",
            file.display(),
            dir.display()
        ))
    })?;
    Ok(dest)
}

/// Synthesis: fills `DataPathOverride` of the Skyrim SE profiles that have the key with an
/// empty value with `data`. The key is found inside each profile's own object; the edit is
/// checked (every other value of the file unchanged) or not made. Returns the new text and the
/// nicknames of the Skyrim SE profiles that have no such key (left as they are), or `None` when
/// nothing is to do.
pub fn synthesis_fill_data(text: &str, data: &Path) -> Option<(String, Vec<String>)> {
    use super::jsonedit::{Step, edit_checked};
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let profiles = v["Profiles"].as_array()?;
    let mut edits = Vec::new();
    let mut without_key = Vec::new();
    for (i, p) in profiles.iter().enumerate() {
        let skyrim = p["TargetRelease"].as_str().is_some_and(|r| r.eq_ignore_ascii_case("SkyrimSE"));
        if !skyrim {
            continue;
        }
        match p.get("DataPathOverride") {
            None => without_key.push(p["Nickname"].as_str().unwrap_or("?").to_string()),
            Some(val) if val.as_str().is_none_or(|s| s.trim().is_empty()) => edits.push((
                vec![Step::Key("Profiles"), Step::Index(i), Step::Key("DataPathOverride")],
                Value::String(data.display().to_string()),
            )),
            Some(_) => {}
        }
    }
    if edits.is_empty() {
        return None;
    }
    edit_checked(text, &edits).map(|t| (t, without_key))
}

/// BodySlide `Config.xml` with `<OutputDataPath>` = `value`: the element's text is replaced
/// (an empty `<OutputDataPath/>` too); a file without the element gets it after
/// `</GameDataPath>`, on its own line with the same indentation. Checked: the new text reads
/// back as `value` and is otherwise the old text. `None` when the file has neither element.
pub fn bodyslide_set_output(text: &str, value: &str) -> Option<String> {
    let esc = value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (open, close, empty) = ("<OutputDataPath>", "</OutputDataPath>", "<OutputDataPath/>");
    let new = if let Some(a) = text.find(open).map(|i| i + open.len()) {
        let b = a + text[a..].find(close)?;
        format!("{}{esc}{}", &text[..a], &text[b..])
    } else if let Some(i) = text.find(empty) {
        format!("{}{open}{esc}{close}{}", &text[..i], &text[i + empty.len()..])
    } else {
        let g = text.find("</GameDataPath>")? + "</GameDataPath>".len();
        let line_start = text[..g].rfind('\n').map_or(0, |i| i + 1);
        let indent: String = text[line_start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
        format!("{}{nl}{indent}{open}{esc}{close}{}", &text[..g], &text[g..])
    };
    (detect::xml_tag(&new, "OutputDataPath").as_deref() == Some(value)).then_some(new)
}

/// Pandora `Settings.json` with `games.SkyrimSE.outputPath` = `out`: the value is replaced in
/// place (formatting kept, checked); a file without the key is rewritten with it (2-space
/// indentation like Pandora's own writer); no file: a new one with the Data folder and the
/// output (what Pandora would fill in from `--tesv`). `None` when the text is not JSON.
pub fn pandora_set_output(text: Option<&str>, data: &Path, out: &Path) -> Option<String> {
    use super::jsonedit::{Step, edit_checked};
    let out_v = Value::String(out.display().to_string());
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
        let v = serde_json::json!({ "games": { "SkyrimSE": {
            "gameDataPath": data.display().to_string(),
            "outputPath": out.display().to_string(),
        } } });
        return serde_json::to_string_pretty(&v).ok();
    };
    let body = text.trim_start_matches('\u{feff}');
    let mut v: Value = serde_json::from_str(body).ok()?;
    if v["games"]["SkyrimSE"].get("outputPath").is_some() {
        let path = vec![Step::Key("games"), Step::Key("SkyrimSE"), Step::Key("outputPath")];
        return edit_checked(text, &[(path, out_v)]);
    }
    let root = v.as_object_mut()?;
    let games = root.entry("games").or_insert_with(|| Value::Object(Default::default()));
    let skyrim = games
        .as_object_mut()?
        .entry("SkyrimSE")
        .or_insert_with(|| Value::Object(Default::default()));
    skyrim.as_object_mut()?.insert("outputPath".into(), out_v);
    serde_json::to_string_pretty(&v).ok()
}

/// What [`point_tool_output`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pointed {
    /// The setting already pointed there (or the tool has no such setting).
    Unchanged,
    /// The file was changed.
    Changed {
        /// The settings file.
        file: PathBuf,
        /// The folder it named before (`None`: none, or no file).
        old: Option<PathBuf>,
        /// The folder it names now.
        new: PathBuf,
        /// The backup of the old file (`None`: there was no file).
        backup: Option<PathBuf>,
    },
}

impl Pointed {
    /// The Russian note for a run's message (said once: the next runs find it unchanged).
    pub fn note(&self, tool: &str) -> Option<String> {
        let Pointed::Changed { file, old, new, backup } = self else { return None };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let was = match old {
            Some(o) => format!("было: {}", o.display()),
            None => "раньше не была задана".to_string(),
        };
        let copy = match backup {
            Some(b) => format!(" Копия прежнего файла — {}.", b.display()),
            None => format!(" Файла не было, DXMod создал {}.", file.display()),
        };
        Some(format!(
            "В собственных настройках {tool} ({name}) папка вывода теперь {} ({was}): он пишет прямо в неё, а \
             не через виртуальную Data, где перезаписал бы файлы других модов.{copy}",
            new.display()
        ))
    }
}

/// Points the tool's own output folder setting (BodySlide `OutputDataPath`, Pandora `outputPath`)
/// at the REAL folder of `mod_name`. A `real_output` generator (BodySlide, Pandora) is pointed
/// even when it writes into the virtual Data today (through the VFS it would rewrite a file that
/// exists in another mod inside that mod), and without an output mod (`None`) at the REAL
/// overwrite folder, never at the virtual Data. Other tools with such a file (Outfit Studio
/// shares BodySlide's) are changed only when they do not write into the Data folder today, and
/// `None` puts them back on the Data folder (MO2's custom overwrite / overwrite applies). The old
/// file is backed up first; the edit is atomic.
pub(crate) fn point_tool_output(core: &Core, spec: &ToolSpec, exe: &Path, mod_name: Option<&str>) -> AppResult<Pointed> {
    if !matches!(spec.config.as_deref(), Some("bodyslide" | "pandora")) {
        return Ok(Pointed::Unchanged);
    }
    let Some(file) = detect::config_file(spec, exe) else { return Ok(Pointed::Unchanged) };
    let (data, mods, overwrite, dxmod) = core.with_session(|s| {
        Ok((
            s.instance.game.data_dir.clone(),
            s.instance.paths.mods.clone(),
            s.instance.paths.overwrite.clone(),
            instance_data_dir(&s.instance),
        ))
    })?;
    let force = spec.real_output;
    let current = detect::read_config(spec, exe).and_then(|c| c.output);
    let target = match mod_name {
        Some(m) => mods.join(m),
        None if spec.real_output => overwrite,
        None => data.clone(),
    };
    match &current {
        Some(c) if super::args::same_path(c, &target) => return Ok(Pointed::Unchanged),
        Some(c) if !force && super::args::same_path(c, &data) => return Ok(Pointed::Unchanged),
        None if !force => return Ok(Pointed::Unchanged),
        _ => {}
    }
    let text = match std::fs::read(&file) {
        Ok(b) => Some(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_err(&file, &e)),
    };
    let new = match (spec.config.as_deref(), &text) {
        (Some("bodyslide"), Some(t)) => {
            let value = format!("{}\\", target.display().to_string().trim_end_matches('\\'));
            bodyslide_set_output(t, &value)
        }
        (Some("bodyslide"), None) => {
            return Err(AppError::new(format!(
                "Нет файла настроек BodySlide {}: без него DXMod не может направить вывод BodySlide в \
                 настоящую папку вывода, и BodySlide записал бы файлы прямо в чужие моды. Переустановите \
                 BodySlide (файл входит в его архив).",
                file.display()
            )));
        }
        (Some("pandora"), t) => pandora_set_output(t.as_deref(), &data, &target),
        _ => None,
    };
    let Some(new) = new else {
        return Err(AppError::new(format!(
            "Не удалось изменить папку вывода в {}: формат файла не тот, что ожидался.",
            file.display()
        )));
    };
    if force {
        // Pandora uses outputPath only when that folder exists (PathSettings.cs).
        std::fs::create_dir_all(&target).map_err(|e| io_err(&target, &e))?;
    }
    let backup = match &text {
        Some(_) => Some(backup_tool_file(&dxmod, &spec.id, &file)?),
        None => None,
    };
    doryx_core::fsutil::atomic_write(&file, new.as_bytes())?;
    core.log(&format!(
        "tools: {}: output folder in {} set to {} (backup {:?})",
        spec.id,
        file.display(),
        target.display(),
        backup
    ));
    Ok(Pointed::Changed { file, old: current, new: target, backup })
}

/// Where Synthesis's .NET, NuGet and temporary data go: everything below
/// `<instance>\tools\dotnet` (the portable SDK's folder, also used when the SDK is a system one).
pub struct DotnetHome {
    pub root: PathBuf,
}

impl DotnetHome {
    pub fn new(root: &Path) -> DotnetHome {
        DotnetHome { root: root.to_path_buf() }
    }
    /// `TEMP` / `TMP` of Synthesis: its working folder (`%TEMP%\Synthesis`: patcher clones,
    /// builds and their `Build.meta`) and NuGet's scratch folder live here.
    pub fn temp(&self) -> PathBuf {
        self.root.join("temp")
    }
    /// `APPDATA` / `LOCALAPPDATA` of the build run (NuGet's user `NuGet.Config`, HTTP cache).
    pub fn roaming(&self) -> PathBuf {
        self.root.join(r"home\AppData\Roaming")
    }
    pub fn local(&self) -> PathBuf {
        self.root.join(r"home\AppData\Local")
    }
    /// Creates the folders the variables point to.
    pub fn create(&self) -> std::io::Result<()> {
        for d in [self.temp(), self.roaming(), self.local(), self.root.join(".nuget"), self.root.join(".home")] {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }
}

/// Environment variables for a launch.
pub type EnvVars = Vec<(OsString, OsString)>;

/// Environment of Synthesis (and the `dotnet` / MSBuild / NuGet processes it starts), with
/// every cache and temporary folder inside `home`:
///
/// - NuGet: `NUGET_PACKAGES`, `NUGET_HTTP_CACHE_PATH` (default `%LOCALAPPDATA%\NuGet\v3-cache`),
///   `NUGET_PLUGINS_CACHE_PATH` (`%LOCALAPPDATA%\NuGet\plugins-cache`), `NUGET_SCRATCH`
///   (`%TEMP%\NuGetScratch`) — https://learn.microsoft.com/nuget/consume-packages/managing-the-global-packages-and-cache-folders;
/// - `TEMP` / `TMP`: Synthesis's working folder is `Path.GetTempPath()\Synthesis`
///   (`WorkingDirectoryProvider.cs`), and the compilers' temporary files;
/// - `DOTNET_CLI_HOME`: the CLI's first-run files; `MSBUILDDISABLENODEREUSE`: no MSBuild nodes
///   stay behind;
/// - `APPDATA` / `LOCALAPPDATA`: NuGet on .NET reads these variables (not the Windows folder
///   API) for its user `NuGet.Config`, which it creates on the first restore, and for its caches
///   (NuGet.Client `NuGetEnvironment.cs` `GetFolderPath`, `Settings.cs`
///   `LoadUserSpecificSettings`). Synthesis restores a version-query project on every start
///   (`QueryNewestLibraryVersions.cs`), inside the VFS too, so both runs get them. Programs that
///   ask Windows for these folders (Synthesis itself, Mutagen reading the game's `plugins.txt`)
///   still get the real ones: the API does not read these variables;
/// - `sdk`: DXMod's portable SDK first on `PATH`, `DOTNET_ROOT`.
pub fn dotnet_env(
    home: &DotnetHome,
    sdk: Option<&Path>,
    path: Option<&std::ffi::OsStr>,
) -> EnvVars {
    let v = |k: &str, val: OsString| (OsString::from(k), val);
    let p = |x: PathBuf| x.into_os_string();
    let mut out = Vec::new();
    if let Some(root) = sdk {
        let mut new_path = OsString::from(root.as_os_str());
        if let Some(p) = path.filter(|p| !p.is_empty()) {
            new_path.push(";");
            new_path.push(p);
        }
        out.push(v("DOTNET_ROOT", root.as_os_str().into()));
        out.push(v("PATH", new_path));
        out.push(v("DOTNET_MULTILEVEL_LOOKUP", "0".into()));
    }
    let r = &home.root;
    out.extend([
        v("NUGET_PACKAGES", p(r.join(r".nuget\packages"))),
        v("NUGET_HTTP_CACHE_PATH", p(r.join(r".nuget\v3-cache"))),
        v("NUGET_PLUGINS_CACHE_PATH", p(r.join(r".nuget\plugins-cache"))),
        v("NUGET_SCRATCH", p(home.temp().join("NuGetScratch"))),
        v("TEMP", p(home.temp())),
        v("TMP", p(home.temp())),
        v("DOTNET_CLI_HOME", p(r.join(".home"))),
        v("DOTNET_CLI_TELEMETRY_OPTOUT", "1".into()),
        v("DOTNET_NOLOGO", "1".into()),
        v("DOTNET_SKIP_FIRST_TIME_EXPERIENCE", "1".into()),
        v("MSBUILDDISABLENODEREUSE", "1".into()),
        v("APPDATA", p(home.roaming())),
        v("LOCALAPPDATA", p(home.local())),
    ]);
    out
}

/// The Russian summary of a run.
pub fn run_message(
    name: &str,
    exit_code: Option<i64>,
    target: &str,
    new: &[String],
    changed: &[String],
) -> String {
    let mut msg = String::new();
    match exit_code {
        Some(0) => {}
        Some(c) => msg.push_str(&format!("{name} завершился с кодом {c}. ")),
        None => msg.push_str(&format!("{name}: код выхода прочитать не удалось. ")),
    }
    let is_plugin = |r: &&String| {
        let l = r.to_lowercase();
        !r.contains(['\\', '/']) && (l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl"))
    };
    let new_plugins: Vec<&String> = new.iter().filter(is_plugin).collect();
    let changed_plugins: Vec<&String> = changed.iter().filter(is_plugin).collect();
    let list = |v: &[&String]| v.iter().take(3).map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
    if new.is_empty() && changed.is_empty() {
        msg.push_str(&format!("{name}: новых и изменённых файлов в {target} нет."));
        return msg;
    }
    if !new_plugins.is_empty() {
        let verb = if new_plugins.len() == 1 { "создан" } else { "созданы" };
        msg.push_str(&format!("{name}: {verb} {} в {target}", list(&new_plugins)));
    } else if !changed_plugins.is_empty() {
        let verb = if changed_plugins.len() == 1 { "обновлён" } else { "обновлены" };
        msg.push_str(&format!("{name}: {verb} {} в {target}", list(&changed_plugins)));
    } else {
        msg.push_str(&format!("{name}: файлы записаны в {target}"));
    }
    let mut parts = Vec::new();
    if !new.is_empty() {
        parts.push(crate::ru::count(new.len(), ["новый файл", "новых файла", "новых файлов"]));
    }
    if !changed.is_empty() {
        parts.push(crate::ru::count(changed.len(), ["изменённый", "изменённых", "изменённых"]));
    }
    msg.push_str(&format!(" ({}).", parts.join(", ")));
    msg
}

/// The output folder of a run and how it is named in messages.
struct Target {
    dir: PathBuf,
    label: String,
    mod_name: Option<String>,
}

/// The Russian message of a failed `folder` run (`how`: how it ended) after [`settle_failed`].
fn failed_run_message(
    how: &str,
    target: &Target,
    previous: Option<&Path>,
    staging: &Path,
    failed: &Path,
    outcome: &Result<usize, (AppError, Option<PathBuf>)>,
    before: &HashMap<String, (String, Stamp)>,
) -> String {
    match outcome {
        Ok(n) => {
            let kept = match (previous, &target.mod_name) {
                (Some(_), _) => format!("Прежний вывод в {} остался как был.", target.label),
                (None, Some(_)) => format!("Мод {} оставлен как до запуска.", target.label),
                (None, None) => overwrite_after_failure(before, &target.dir),
            };
            let moved = if *n > 0 {
                format!(
                    " Неполный вывод этого запуска ({}) перенесён в {}.",
                    crate::ru::count(*n, ["файл", "файла", "файлов"]),
                    failed.display()
                )
            } else {
                " Файлов этот запуск не оставил.".to_string()
            };
            format!("{how}, поэтому его вывод не принят. {kept}{moved}")
        }
        Err((e, left)) => {
            let prev = match (previous, left) {
                (None, _) => String::new(),
                (Some(_), None) => format!(" Прежний вывод возвращён в {}.", target.label),
                (Some(_), Some(p)) => format!(
                    " Прежний вывод вернуть целиком не удалось: он (или его часть) лежит в {} — перенесите \
                     его в {} вручную.",
                    p.display(),
                    target.label
                ),
            };
            format!(
                "{how}, поэтому его вывод не принят, но убрать его целиком не удалось: {e}.{prev} Перенесённая \
                 часть нового вывода — в {}, остальное осталось в {} или в {}.",
                failed.display(),
                staging.display(),
                target.label
            )
        }
    }
}

/// How `runTool` runs a tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOptions {
    /// With the tool's own unattended switches (Pandora `--auto_run --auto_close`), closed by
    /// DXMod after [`UNATTENDED_DEADLINE`]; a crash, a non-zero exit, no new or changed file in
    /// the output or (Pandora) an `Engine.log` without a finished build is an error.
    pub unattended: bool,
    /// «Автоперегенерация»: a command-line build (BodySlide) with its own arguments and extra
    /// mapping; its flow judges the result and writes the record.
    pub cli: Option<CliRun>,
}

/// A command-line build of a tool (BodySlide `--groupbuild` / `--build`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliRun {
    /// Replaces the tool's arguments for this run.
    pub args: String,
    /// Folders mapped into the virtual Data above every mod for this run only (the group file).
    pub extra: Vec<PathBuf>,
}

/// How long an unattended run may take before DXMod closes the tool.
pub const UNATTENDED_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The arguments with the tool's unattended switches added (`a|b`: aliases, the first is added
/// when none of them is there; see `ToolSpec::unattended_args`).
pub fn with_unattended(args: &str, switches: &str) -> String {
    let mut out = args.trim().to_string();
    for group in switches.split_whitespace() {
        let aliases: Vec<&str> = group.split('|').filter(|a| !a.is_empty()).collect();
        if let Some(first) = aliases.first()
            && !aliases.iter().any(|a| super::args::has_flag(&out, a))
        {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(first);
        }
    }
    out
}

/// Name of the game's Data folder in the guard's lists and backups (never a mod name: those come
/// from folder names in `mods\`, this one is reported only for the game's own folder).
pub const GAME_DATA_NAME: &str = "Data игры";
/// Name of overwrite in the guard (MO2 refuses it as a mod name).
const OVERWRITE_NAME: &str = "overwrite";

/// What the guard watches for one run (see [`super::guard`]).
struct GuardPlan {
    /// Other enabled mods and the game's Data (not the output, not the tool's own mod).
    watched: Vec<Watched>,
    /// Overwrite, when the output is not overwrite (reported apart).
    overwrite: Option<Watched>,
    since: SystemTime,
    /// The pre-run copy of a known generator: its folder and manifest.
    backup: Option<(PathBuf, BackupManifest)>,
}

/// What the guard found after a run.
#[derive(Debug, Default)]
struct GuardFound {
    changed: Vec<Hit>,
    gone: Vec<Hit>,
    overwrite: Vec<Hit>,
}

impl GuardPlan {
    fn check(&self) -> GuardFound {
        let mut all = self.watched.clone();
        all.extend(self.overwrite.clone());
        let hits = guard::changed_since(&all, self.since);
        let (overwrite, changed): (Vec<Hit>, Vec<Hit>) = hits
            .into_iter()
            .partition(|h| self.overwrite.as_ref().is_some_and(|o| o.name == h.name));
        let gone = match &self.backup {
            Some((_, m)) => guard::vanished(m, |name| {
                self.watched.iter().find(|w| w.name == name).map(|w| w.dir.clone())
            }),
            None => Vec::new(),
        };
        GuardFound { changed, gone, overwrite }
    }
}

/// The Russian part of a run's message about what the tool did outside its output: other mods
/// (and the game's Data), where their pre-run copy is, overwrite. `None`: nothing.
fn guard_message(tool: &str, found: &GuardFound, backup: Option<&(PathBuf, BackupManifest)>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(line) = guard::other_mods_line(tool, &found.changed, &found.gone) {
        parts.push(line);
        let all: Vec<&Hit> = found.changed.iter().chain(&found.gone).collect();
        let saved = |h: &&&Hit| {
            backup.is_some_and(|(_, m)| {
                m.files.iter().any(|e| e.mod_name == h.name && eq_fold(&e.file, &h.rel))
            })
        };
        let n = all.iter().filter(saved).count();
        match (backup, n) {
            (Some((dir, _)), n) if n == all.len() => {
                parts.push(format!("Их копия до запуска — в {}.", dir.display()))
            }
            (Some((dir, _)), n) if n > 0 => parts.push(format!(
                "Копия {} из них до запуска — в {}; для остальных копии нет.",
                n,
                dir.display()
            )),
            _ => parts.push("Копии их прежнего вида у DXMod нет.".to_string()),
        }
        parts.push("Полный список — в dxmod.log.".to_string());
    }
    if !found.overwrite.is_empty() {
        let n = found.overwrite.len();
        let verb = if crate::ru::plural(n, ["1", "2", "5"]) == "1" {
            "появился или изменился"
        } else {
            "появились или изменились"
        };
        parts.push(format!(
            "Ещё в overwrite за время запуска {verb} {}.",
            crate::ru::count(n, ["файл", "файла", "файлов"])
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// What [`Core::pandora_prepare`] did.
#[derive(Debug, Default)]
struct PandoraPrep {
    /// Files of Pandora's previous output, relative to Data.
    previous_rels: Vec<String>,
    /// Active patches in `ActiveMods.json` (`None`: none or unreadable).
    active: Option<usize>,
    notes: Vec<String>,
}

impl Core {
    /// `runTool`.
    pub fn run_tool(self: &Arc<Self>, id: &str) -> AppResult<ToolRunResult> {
        self.run_tool_with(id, RunOptions::default())
    }

    /// `runTool` with options (see [`RunOptions`]).
    pub fn run_tool_with(self: &Arc<Self>, id: &str, opts: RunOptions) -> AppResult<ToolRunResult> {
        self.wait_ready();
        let reg = Registry::embedded();
        let spec = reg
            .get(id)
            .ok_or_else(|| AppError::new(format!("Неизвестный инструмент «{id}»")))?;
        if opts.unattended && spec.unattended_args.is_none() && opts.cli.is_none() {
            return Err(AppError::new(format!(
                "{} не умеет работать без участия (у него нет своих ключей автозапуска): запустите его \
                 обычной кнопкой.",
                spec.name
            )));
        }
        // One timeline event for the run (its output is in mod files: recorded even when the
        // lists did not change).
        let mut op = self.timeline_op(crate::api::TimelineEventKind::Tool);
        op.always();
        op.set_title(format!("Инструмент: {}", spec.name));
        self.ensure_not_busy()?;
        let regen_tool = crate::regen::model::RegenTool::from_id(&spec.id);
        if regen_tool.is_some()
            && let Some(r) = crate::state::lock(&self.regen.recovery).clone()
        {
            return Err(AppError::new(r));
        }
        let detected = self.tools_detected(true)?;
        let d: Detected = detected
            .iter()
            .find(|d| d.id == spec.id)
            .cloned()
            .ok_or_else(|| AppError::new(format!("Неизвестный инструмент «{id}»")))?;
        let Some(exe_path) = d.exe.clone() else {
            return Err(AppError::new(format!(
                "{} не найден в сборке: скачайте его или укажите exe.",
                spec.name
            )));
        };
        let (inst_dir, mods_dir, overwrite, data_dir, dxmod) = self.with_session(|s| {
            Ok((
                s.instance.dir.clone(),
                s.instance.paths.mods.clone(),
                s.instance.paths.overwrite.clone(),
                s.instance.game.data_dir.clone(),
                instance_data_dir(&s.instance),
            ))
        })?;

        // The output mod: created (and enabled) when it does not exist; recorded as MO2's
        // custom overwrite of the title.
        let output_mod = d.output_mod.clone();
        // A `folder` tool empties its output mod before generating: never one another tool
        // writes into too (TexGen and DynDOLOD in one mod).
        if spec.output_kind == "folder"
            && d.args.user_output.is_none()
            && let Some(m) = &output_mod
            && let Some(other) = detect::output_shared_with(reg, &detected, &spec.id, m)
        {
            return Err(AppError::new(format!(
                "{} не запущен: {}.",
                spec.name,
                detect::shared_output_problem(reg, &spec.id, &other.id, m)
            )));
        }
        let mut pre_notes: Vec<String> = Vec::new();
        if let Some(m) = &output_mod
            && !d.output_from_tool
        {
            // The profile's output mod is never turned on behind the user's back: one that is off
            // in this profile (MO2 keeps the output per profile) stops the run; a missing one is
            // created, and the message says so.
            let enabled = self.with_session(|s| {
                Ok(s.profile.mods.iter().find(|x| eq_fold(&x.name, m)).map(|x| x.enabled))
            })?;
            match enabled {
                Some(false) => {
                    return Err(AppError::new(format!(
                        "{} не запущен: мод вывода «{m}» выключен в этом профиле. DXMod не включает его сам: \
                         включите его или выберите другой мод вывода.",
                        spec.name
                    )));
                }
                None => {
                    self.ensure_output_mod(m)?;
                    pre_notes.push(format!("Мода вывода «{m}» не было: DXMod создал его и включил (вверху списка)."));
                }
                Some(true) => {}
            }
            self.write_custom_overwrite(&d.title, Some(m))?;
        }
        let target = match (&d.args.user_output, &output_mod) {
            (Some(own), _) if spec.output_kind == "folder" => Target {
                dir: own.clone(),
                label: format!("папке {}", own.display()),
                mod_name: None,
            },
            (_, Some(m)) => Target {
                dir: mods_dir.join(m),
                label: format!("«{m}»"),
                mod_name: Some(m.clone()),
            },
            (_, None) => Target {
                dir: overwrite.clone(),
                label: "overwrite".into(),
                mod_name: None,
            },
        };

        // A generator with its own output setting (BodySlide, Pandora) writes straight into the
        // REAL output folder (the output mod's, or overwrite's without one): through the virtual
        // Data a file that already exists in another mod would be rewritten inside that mod (usvfs
        // sends the write there; MO2 does the same).
        let real_out = spec.real_output;
        if real_out {
            let pointed = point_tool_output(self, spec, &exe_path, target.mod_name.as_deref())
                .map_err(|e| AppError::new(format!("{} не запущен: {e}", spec.name)))?;
            pre_notes.extend(pointed.note(&spec.name));
        }
        let is_pandora = spec.config.as_deref() == Some("pandora");
        let (prep, index) = if is_pandora {
            let index = self.providers_index()?;
            let p = self
                .pandora_prepare(spec, &target, &data_dir, &dxmod, &index)
                .map_err(|e| AppError::new(format!("{} не запущен: {e}", spec.name)))?;
            pre_notes.extend(p.notes.iter().cloned());
            let note = target.mod_name.as_deref().and_then(|m| {
                output_priority_note(&index, m, &target.dir, &pandora_candidates(&exe_path, &p.previous_rels))
            });
            if let Some(w) = note {
                self.log(&format!("tools: {id}: {w}"));
                pre_notes.push(w);
            }
            (Some(p), Some(index))
        } else {
            (None, None)
        };

        // A `folder` tool writes into DXMod's output folder. What an earlier run left there (and
        // `<id>-old …` folders of older DXMod versions) goes to dxmod\replaced; nothing is deleted.
        let staging = (spec.output_kind == "folder" && d.args.user_output.is_none())
            .then(|| d.output_dir.clone())
            .flatten();
        if let Some(st) = &staging {
            for old in sweep_staging(st, &dxmod.join(crate::install::REPLACED_DIR), &spec.id)? {
                self.log(&format!("tools: earlier output of {id} moved to {}", old.display()));
            }
            std::fs::create_dir_all(st).map_err(|e| io_err(st, &e))?;
        }
        // dyndolod.info «Updating»: «Remove or backup old TexGen output, old DynDOLOD output»
        // before generating again. The output mod's previous files (not its meta.ini) go to
        // dxmod\replaced\<mod> <time> before the tool starts, so it neither reads nor mixes with
        // them; they come back when the run produces nothing.
        let previous = match (&staging, &target.mod_name) {
            (Some(_), Some(m)) => move_aside(
                &target.dir,
                &dxmod.join(crate::install::REPLACED_DIR).join(format!("{m} {}", stamp_now())),
            )?,
            _ => None,
        };

        // Tool settings and environment (Synthesis: its Data folder, .NET and caches off C:).
        let (env, notes) = if spec.config.as_deref() == Some("synthesis") {
            let notes = self.synthesis_fill(&exe_path, &data_dir, &dxmod)?;
            (self.synthesis_env(&inst_dir)?, notes)
        } else {
            (Vec::new(), Vec::new())
        };

        let binary_in_mods = strip_prefix_ci(&exe_path, &mods_dir).is_some();
        // Pandora's own `--output` / `-o` must not send it anywhere else for this run (removed
        // before the unattended switches are added, so they are never taken as its value).
        let strip = (is_pandora && real_out).then_some(target.dir.as_path());
        let unattended = spec.unattended_args.as_deref().filter(|_| opts.unattended);
        let (arguments, removed) = match &opts.cli {
            Some(c) => (c.args.clone(), Vec::new()),
            None => run_arguments(&d.args.args, strip, unattended),
        };
        if !removed.is_empty() {
            self.log(&format!("tools: {id}: output switches removed from the arguments for this run: {removed:?}"));
            pre_notes.push(format!(
                "Ключ вывода {} убран из аргументов {} на этот запуск: вывод идёт только в {}.",
                removed.iter().map(|r| format!("«{r}»")).collect::<Vec<_>>().join(", "),
                spec.name,
                target.label
            ));
        }
        // Pandora never reads its own previous output from the virtual Data: its output mod is
        // left out of the run's VFS. Overwrite (no output mod) stays: it holds other files too.
        let hide = if spec.hide_output_mod && real_out && target.mod_name.is_some() {
            vec![target.dir.clone()]
        } else {
            Vec::new()
        };
        let launch = ToolLaunch {
            exe: CoreExecutable {
                title: d.title.clone(),
                binary_raw: exe_path.display().to_string(),
                binary: exe_path.clone(),
                binary_exists: true,
                binary_in_mods,
                arguments,
                working_directory_raw: d
                    .working_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                working_directory: d.working_dir.clone(),
                steam_app_id: d.steam_app_id.clone(),
                toolbar: false,
                own_icon: true,
                hide: false,
                minimize_to_system_tray: false,
            },
            env,
            hide,
            extra: opts.cli.as_ref().map(|c| c.extra.clone()).unwrap_or_default(),
            deadline: opts.unattended.then_some(UNATTENDED_DEADLINE),
        };
        // The guard: the other mods as they are now, and a copy of what a known generator may
        // write into them.
        let mut guard = match self.guard_plan(&target, &exe_path) {
            Ok(g) => g,
            Err(e) => {
                self.restore_after_refusal(previous.as_deref(), &target.dir);
                return Err(e);
            }
        };
        if let (Some(p), Some(index)) = (&prep, &index) {
            let rels = pandora_candidates(&exe_path, &p.previous_rels);
            match self.pandora_backup(spec, &rels, &target.dir, index, &dxmod) {
                Ok(b) => guard.backup = b,
                Err(e) => {
                    self.restore_after_refusal(previous.as_deref(), &target.dir);
                    return Err(AppError::new(format!(
                        "{} не запущен: не удалось сделать копию файлов других модов, которые он может \
                         изменить: {e}",
                        spec.name
                    )));
                }
            }
        }
        // «Автоперегенерация»: the generator's inputs as the run starts (a command-line build's
        // flow captures its own).
        let capture = match regen_tool {
            Some(t) if opts.cli.is_none() => {
                self.regen_capture(t, target.mod_name.as_deref(), &target.dir, &exe_path, d.version.clone(), opts.unattended)
            }
            _ => None,
        };
        let before = snapshot_files(&target.dir);
        self.log(&format!(
            "tools: run {id}: {} {} (title {}, output {}{}{})",
            exe_path.display(),
            launch.exe.arguments,
            d.title,
            target.dir.display(),
            if launch.hide.is_empty() { "" } else { ", hidden from the VFS" },
            if opts.unattended { ", unattended" } else { "" }
        ));
        *lock(&self.tools.running) = Some(spec.id.clone());
        self.emit_tools();
        let started = Instant::now();
        guard.since = SystemTime::now() - guard::SLACK;
        let core = self.clone();
        let ran = self.launch_tool_blocking(&launch, |exit: &LaunchExit| {
            let post = core.after_tool(spec, &target, staging.as_deref(), previous.as_deref(), &before, exit, &dxmod);
            let t = Instant::now();
            let found = guard.check();
            core.log(&format!(
                "tools: guard after {id}: {} watched folders in {} ms, {} changed, {} gone, {} in overwrite",
                guard.watched.len() + usize::from(guard.overwrite.is_some()),
                t.elapsed().as_millis(),
                found.changed.len(),
                found.gone.len(),
                found.overwrite.len()
            ));
            (post, found)
        });
        *lock(&self.tools.running) = None;
        self.tools_changed();
        let (exit, posted) = match ran {
            Ok(r) => r,
            Err(e) => {
                // Not started: the previous output goes back.
                self.restore_after_refusal(previous.as_deref(), &target.dir);
                self.emit_tools();
                return Err(e);
            }
        };
        let (post, found) = match posted {
            Some((p, f)) => (Some(p), f),
            None => (None, GuardFound::default()),
        };
        let duration_ms = started.elapsed().as_millis() as u64;
        let (new, changed, mut message) = match post {
            Some(Ok(v)) => v,
            Some(Err(e)) => (Vec::new(), Vec::new(), format!("{}: {e}", spec.name)),
            None => (
                Vec::new(),
                Vec::new(),
                format!("{}: после выхода программы произошла внутренняя ошибка DXMod (dxmod.log).", spec.name),
            ),
        };
        if exit.cancelled {
            message = format!("Пересборка отменена: DXMod закрыл {}. {message}", spec.name);
        } else if exit.timed_out {
            message = format!(
                "{} не закрылся сам за {} мин, DXMod закрыл его. {message}",
                spec.name,
                UNATTENDED_DEADLINE.as_secs() / 60
            );
        } else if exit.crashed
            && exit.exit_code.is_some_and(|c| c < 0)
            && !message.starts_with(&format!("{} завершился аварийно", spec.name))
        {
            message = format!("{} завершился аварийно. {message}", spec.name);
        }
        for n in pre_notes.iter().chain(&notes) {
            message.push(' ');
            message.push_str(n);
        }
        // What the tool did outside its output.
        let guard_text = guard_message(&spec.name, &found, guard.backup.as_ref());
        if let Some(g) = &guard_text {
            message.push(' ');
            message.push_str(g);
        }
        for h in found.changed.iter().chain(&found.gone) {
            self.log(&format!("tools: {id} changed outside its output: {} \\ {}", h.name, h.rel));
        }
        for h in &found.overwrite {
            self.log(&format!("tools: {id} changed in overwrite: {}", h.rel));
        }
        // An unattended run must have finished its work.
        let failure = if exit.cancelled {
            Some(format!("{} закрыт по отмене", spec.name))
        } else if opts.unattended && opts.cli.is_none() {
            // Pandora writes its Engine.log and lists into its real output folder.
            let pandora = prep.as_ref().map(|p| (target.dir.as_path(), p.active));
            unattended_failure(spec, &exit, &target.label, &new, &changed, guard.since, pandora)
        } else {
            None
        };
        let last = LastRun {
            at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            exit_code: exit.exit_code,
            duration_ms,
            new_files: new.len(),
            changed_files: changed.len(),
        };
        if let Err(e) = ToolsFile::update(&dxmod, |f| {
            f.tools.entry(spec.id.clone()).or_default().last_run = Some(last.clone());
        }) {
            self.log(&format!("tools: lastRun of {id} not saved: {e}"));
        }
        self.preflight_list_changed();
        self.tools_changed();
        self.emit_tools();
        if let Some(f) = &failure {
            message = format!("Запуск без участия не удался: {f}. {message}");
        }
        self.log(&format!("tools: {id} done: {message}"));
        op.set_detail(Some(timeline_detail(&message, &found)));
        if failure.is_some() {
            return Err(AppError::new(message));
        }
        let mut other: Vec<ChangedFile> = found
            .changed
            .iter()
            .chain(&found.gone)
            .map(|h| ChangedFile { r#mod: h.name.clone(), file: h.rel.clone() })
            .collect();
        other.sort_by(|a, b| (&a.r#mod, &a.file).cmp(&(&b.r#mod, &b.file)));
        let result = ToolRunResult {
            exit_code: exit.exit_code,
            duration_ms,
            output_mod: target.mod_name.clone(),
            new_files: new.len(),
            changed_files: changed.len(),
            message,
            changed_in_other_mods: other,
            previous_output: previous.filter(|p| p.is_dir()),
        };
        // «Автоперегенерация»: the record of this build, when the tool's own evidence says it
        // built something (else only the log says why not).
        if let Some(cap) = &capture
            && !run_failed(exit.exit_code, exit.crashed)
        {
            match self.regen_record_run(cap, &result, None) {
                Ok(p) => self.log(&format!("tools: {id}: inputs recorded in {}", p.display())),
                Err(why) => self.log(&format!("tools: {id}: no regen record: {why}")),
            }
        }
        Ok(result)
    }

    /// The previous output of a `folder` tool goes back when the run does not start.
    fn restore_after_refusal(&self, previous: Option<&Path>, dir: &Path) {
        if let Some(p) = previous
            && let Err(re) = restore_previous(p, dir)
        {
            self.log(&format!("tools: previous output not restored from {}: {re}", p.display()));
        }
    }

    /// The folders the guard watches for a run into `target`: every enabled mod except the
    /// output and the mod the tool itself lives in (its settings and logs are its own), the
    /// game's Data, and overwrite apart when the output is not overwrite.
    fn guard_plan(&self, target: &Target, exe: &Path) -> AppResult<GuardPlan> {
        self.with_session(|s| {
            let own = |dir: &Path| strip_prefix_ci(exe, dir).is_some();
            let mut watched: Vec<Watched> = s
                .profile
                .enabled_mod_folders()
                .filter(|m| !m.is_separator)
                .filter_map(|m| Some((m.name.clone(), m.path.clone()?)))
                .filter(|(_, p)| !super::args::same_path(p, &target.dir) && !own(p))
                .map(|(name, dir)| Watched { name, dir })
                .collect();
            watched.push(Watched {
                name: GAME_DATA_NAME.into(),
                dir: s.instance.game.data_dir.clone(),
            });
            let ow = &s.instance.paths.overwrite;
            let overwrite = (!super::args::same_path(ow, &target.dir)).then(|| Watched {
                name: OVERWRITE_NAME.into(),
                dir: ow.clone(),
            });
            Ok(GuardPlan {
                watched,
                overwrite,
                since: SystemTime::now(),
                backup: None,
            })
        })
    }

    /// The first copy of `rel` in the virtual Data as the session maps it (overwrite, then the
    /// enabled mods from the highest priority, then the game's Data), skipping `except`.
    pub(crate) fn virtual_file(&self, rel: &str, except: &Path) -> AppResult<Option<PathBuf>> {
        self.with_session(|s| {
            let mut dirs: Vec<PathBuf> = vec![s.instance.paths.overwrite.clone()];
            let mut mods: Vec<PathBuf> = s.profile.enabled_mod_folders().filter_map(|m| m.path.clone()).collect();
            mods.reverse();
            dirs.extend(mods);
            dirs.push(s.instance.game.data_dir.clone());
            Ok(dirs
                .into_iter()
                .filter(|d| !super::args::same_path(d, except))
                .map(|d| d.join(rel))
                .find(|p| p.is_file()))
        })
    }

    /// Pandora before a run (see [`super::pandora`]); its output is always a REAL folder (the
    /// output mod's or overwrite): `PreviousOutput.txt` there is moved off the virtual Data (backed
    /// up first), the patch selection `ActiveMods.json` is brought along when the folder has none
    /// (from this profile's virtual Data), and the files of the previous output (relative to Data)
    /// and the number of active patches are read.
    fn pandora_prepare(
        &self,
        spec: &ToolSpec,
        target: &Target,
        data: &Path,
        dxmod: &Path,
        index: &doryx_core::ConflictIndex,
    ) -> AppResult<PandoraPrep> {
        use super::pandora::{ACTIVE_MODS, ENGINE_DIR, PREVIOUS_OUTPUT, active_mods, rewrite_previous_output};
        let out = target.dir.as_path();
        let mut prep = PandoraPrep::default();
        let rel_prev = format!("{ENGINE_DIR}\\{PREVIOUS_OUTPUT}");
        let rel_active = format!("{ENGINE_DIR}\\{ACTIVE_MODS}");
        let prev = out.join(&rel_prev);
        if let Some(bytes) = doryx_core::fsutil::read_optional(&prev)? {
            let text = String::from_utf8_lossy(&bytes);
            let r = rewrite_previous_output(&text, data, out);
            if let Some(new) = &r.text {
                let backup = backup_tool_file(dxmod, &spec.id, &prev)?;
                crate::timeline::store::write_durable(&prev, new.as_bytes()).map_err(|e| io_err(&prev, &e))?;
                self.log(&format!(
                    "tools: {}: {} rewritten for the real output ({} paths moved off the virtual Data, {} dropped: {:?}; backup {})",
                    spec.id,
                    prev.display(),
                    r.moved,
                    r.dropped.len(),
                    r.dropped,
                    backup.display()
                ));
                if r.moved > 0 {
                    // Through the virtual Data each listed file is deleted where it is found: in
                    // the output itself, or (when the output has none or loses the conflict) in
                    // another mod or the game's Data.
                    let elsewhere = r.rels[..]
                        .iter()
                        .filter(|rel| {
                            index
                                .winner(rel)
                                .is_some_and(|w| !super::args::same_path(&index.origins()[w as usize].path, out))
                        })
                        .count();
                    let what = if elsewhere > 0 {
                        format!(
                            "и через виртуальную Data часть из них ({elsewhere} из {}) удалилась бы в других модах",
                            r.rels.len()
                        )
                    } else {
                        "сейчас все они в папке вывода, но через виртуальную Data удаление шло бы туда, где файл \
                         найдётся"
                            .to_string()
                    };
                    prep.notes.push(format!(
                        "Список прошлого вывода Pandora ({PREVIOUS_OUTPUT}) переведён на папку вывода {}: перед \
                         сборкой Pandora удаляет файлы из этого списка, {what}. Копия старого списка — {}.",
                        target.label,
                        backup.display()
                    ));
                }
            }
            prep.previous_rels = r.rels;
        }
        let active = out.join(&rel_active);
        if !active.is_file()
            && let Some(src) = self.virtual_file(&rel_active, out)?
        {
            let bytes = std::fs::read(&src).map_err(|e| io_err(&src, &e))?;
            if let Some(p) = active.parent() {
                std::fs::create_dir_all(p).map_err(|e| io_err(p, &e))?;
            }
            crate::timeline::store::write_durable(&active, &bytes).map_err(|e| io_err(&active, &e))?;
            self.log(&format!("tools: {}: {} copied from {}", spec.id, active.display(), src.display()));
            prep.notes.push(format!(
                "Выбор патчей Pandora ({ACTIVE_MODS}) скопирован в папку вывода {} из {}, чтобы Pandora его нашла.",
                target.label,
                src.display()
            ));
        }
        prep.active = std::fs::read_to_string(&active).ok().and_then(|t| active_mods(&t));
        Ok(prep)
    }

    /// Copies `rels` (the files Pandora may write) that live in other mods (or the game's Data)
    /// into `<instance>\dxmod\backups\tools\pandora-<time>\<mod>\<file>` (on the owner's build
    /// about 115 files, 21 MB); the newest 5 such copies are kept. `None`: nothing to copy.
    fn pandora_backup(
        &self,
        spec: &ToolSpec,
        rels: &[String],
        out: &Path,
        index: &doryx_core::ConflictIndex,
        dxmod: &Path,
    ) -> AppResult<Option<(PathBuf, BackupManifest)>> {
        let mut files: Vec<guard::ToBackUp> = Vec::new();
        for rel in rels {
            for &o in index.providers(rel).unwrap_or(&[]) {
                let origin = &index.origins()[o as usize];
                if super::args::same_path(&origin.path, out) {
                    continue;
                }
                let name = match origin.kind {
                    doryx_core::OriginKind::Mod => origin.name.clone(),
                    doryx_core::OriginKind::GameData => GAME_DATA_NAME.to_string(),
                    doryx_core::OriginKind::Overwrite => continue,
                };
                files.push((name, origin.path.clone(), rel.clone()));
            }
        }
        let stamp = stamp_now();
        let root = dxmod.join("backups").join("tools");
        let dir = crate::tools::install::free_dir(&root.join(format!("{}-{stamp}", spec.id)));
        let started = Instant::now();
        let m = guard::backup_files(&dir, &spec.id, &stamp, &files).map_err(|e| AppError::new(e.to_string()))?;
        if let Some(m) = &m {
            let bytes: u64 = m.files.iter().map(|f| f.size).sum();
            self.log(&format!(
                "tools: {}: {} files of other mods ({bytes} bytes) backed up in {} ms to {}",
                spec.id,
                m.files.len(),
                started.elapsed().as_millis(),
                dir.display()
            ));
            for old in guard::prune_backups(&root, &spec.id, 5) {
                self.log(&format!("tools: old backup removed: {}", old.display()));
            }
        }
        Ok(m.map(|m| (dir, m)))
    }

    /// Who provides each file of the current list: the session's conflict index when it is up
    /// to date, else a fresh one (~0.4 s on the owner's build).
    pub(crate) fn providers_index(&self) -> AppResult<Arc<doryx_core::ConflictIndex>> {
        let (cached, inst, profile) = self.with_session(|s| {
            let fresh = s.index.clone().filter(|_| s.index_generation == s.generation);
            Ok((fresh, s.instance.clone(), s.profile.clone()))
        })?;
        Ok(match cached {
            Some(i) => i,
            None => Arc::new(doryx_core::ConflictIndex::for_profile(&inst, &profile)),
        })
    }
}

/// Files Pandora may write, relative to Data: `meshes\<path inside its template>`, its other
/// outputs and the files of its previous output.
fn pandora_candidates(exe: &Path, previous_rels: &[String]) -> Vec<String> {
    let mut rels = exe.parent().map(super::pandora::output_candidates).unwrap_or_default();
    rels.extend(previous_rels.iter().cloned());
    rels.sort_by_key(|r| fold_case(r).into_owned());
    rels.dedup_by(|a, b| eq_fold(a, b));
    rels
}

/// When the output mod loses (in the game) files Pandora builds to a mod or overwrite above it:
/// the Russian warning naming them. Without DXMod those files were rewritten in place, so the
/// order did not matter; now the output must win. `None` for overwrite (it always wins) or when
/// nothing above has those files.
///
/// The index's origins rise with priority (game Data first, the mods from the bottom of the list
/// to the top, overwrite last; `doryx_core::vfs::profile_origins`), as the VFS maps them: a larger
/// position wins (checked by `tests::tools::origins_rise_with_priority_like_the_vfs`).
pub(crate) fn output_priority_note(
    index: &doryx_core::ConflictIndex,
    m: &str,
    dir: &Path,
    rels: &[String],
) -> Option<String> {
    let origins = index.origins();
    let out = origins
        .iter()
        .position(|o| o.kind == doryx_core::OriginKind::Mod && super::args::same_path(&o.path, dir))?;
    let mut above: Vec<(String, usize)> = Vec::new();
    for rel in rels {
        let Some(ps) = index.providers(rel) else { continue };
        for &p in ps.iter().filter(|&&p| p as usize > out) {
            let o = &origins[p as usize];
            let name = match o.kind {
                doryx_core::OriginKind::Overwrite => OVERWRITE_NAME.to_string(),
                _ => o.name.clone(),
            };
            match above.iter_mut().find(|(n, _)| *n == name) {
                Some((_, c)) => *c += 1,
                None => above.push((name, 1)),
            }
        }
    }
    if above.is_empty() {
        return None;
    }
    above.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let list: Vec<String> = above.iter().take(5).map(|(n, c)| format!("{n} ({c})")).collect();
    let more = if above.len() > 5 { format!(" и ещё {}", above.len() - 5) } else { String::new() };
    Some(format!(
        "Внимание: мод вывода «{m}» стоит в списке ниже, чем {}{more}: у них есть файлы, которые собирает Pandora, \
         и в игре победят они, а не её новый вывод. Поднимите «{m}» выше них.",
        list.join(", ")
    ))
}

/// The arguments of a run: the user's, without Pandora's output switches that name another folder
/// than `strip` (first, so an added switch is never taken as their value), then the unattended
/// switches. Returns them and the removed switches.
pub(crate) fn run_arguments(args: &str, strip: Option<&Path>, unattended: Option<&str>) -> (String, Vec<String>) {
    let (args, removed) = match strip {
        Some(out) => super::pandora::strip_output_switch(args, out),
        None => (args.to_string(), Vec::new()),
    };
    match unattended {
        Some(u) => (with_unattended(&args, u), removed),
        None => (args, removed),
    }
}

/// Why an unattended run cannot count as done (`None`: it can).
/// `pandora`: its real output folder and the active patches before the run.
pub(crate) fn unattended_failure(
    spec: &ToolSpec,
    exit: &LaunchExit,
    label: &str,
    new: &[String],
    changed: &[String],
    since: SystemTime,
    pandora: Option<(&Path, Option<usize>)>,
) -> Option<String> {
    if exit.timed_out {
        return Some(format!("{} не закрылся сам", spec.name));
    }
    if exit.crashed || exit.exit_code != Some(0) {
        return Some(match exit.exit_code {
            Some(c) => format!("{} завершился с кодом {c}", spec.name),
            None => format!("код выхода {} прочитать не удалось", spec.name),
        });
    }
    let mut written: Vec<&String> = new.iter().chain(changed).collect();
    if let Some((out, active)) = pandora {
        // Pandora's exit code is 0 for a failed build too (Program.Main is void).
        let log = out.join(super::pandora::ENGINE_LOG);
        let fresh = std::fs::metadata(&log)
            .ok()
            .and_then(|m| m.modified().ok())
            .is_some_and(|t| t >= since);
        if !fresh {
            return Some(format!("Pandora не записала новый Engine.log ({})", log.display()));
        }
        let text = std::fs::read(&log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        if let Err(why) = super::pandora::engine_log_verdict(&text, active) {
            return Some(why);
        }
        // SaveMetaData lists only the files it exported: an empty or old list is no build.
        if !super::pandora::previous_output_written(out, since) {
            return Some(format!(
                "Pandora не записала новый непустой список собранных файлов ({}\\{})",
                super::pandora::ENGINE_DIR,
                super::pandora::PREVIOUS_OUTPUT
            ));
        }
        // Its log and lists are no output.
        written.retain(|r| !super::pandora::is_bookkeeping(r));
    }
    if written.is_empty() {
        return Some(format!("{} не записал ни одного нового или изменённого файла в {label}", spec.name));
    }
    None
}

/// The timeline detail of a run: its message, then the files changed outside the output (at
/// most 40, the rest counted).
fn timeline_detail(message: &str, found: &GuardFound) -> String {
    let all: Vec<&Hit> = found.changed.iter().chain(&found.gone).collect();
    if all.is_empty() {
        return message.to_string();
    }
    let mut s = format!("{message}\nФайлы других модов:");
    for h in all.iter().take(40) {
        s.push_str(&format!("\n• {}: {}", h.name, h.rel));
    }
    if all.len() > 40 {
        s.push_str(&format!("\n… и ещё {}", all.len() - 40));
    }
    s
}

impl Core {
    /// After the tool's process tree ended (Root cleared, before `exited`): the output of a
    /// `folder` tool moved into the output, the diff, the profile read again.
    #[allow(clippy::too_many_arguments)]
    fn after_tool(
        self: &Arc<Self>,
        spec: &ToolSpec,
        target: &Target,
        staging: Option<&Path>,
        previous: Option<&Path>,
        before: &HashMap<String, (String, Stamp)>,
        exit: &LaunchExit,
        dxmod: &Path,
    ) -> AppResult<(Vec<String>, Vec<String>, String)> {
        let mut extra = String::new();
        let mut replaced = Vec::new();
        // Set when the previous output came back: the files of this run, diffed before that.
        let mut settled: Option<(Vec<String>, Vec<String>, String)> = None;
        if let Some(st) = staging {
            let produced = !snapshot_files(st).is_empty();
            match previous {
                _ if run_failed(exit.exit_code, exit.crashed) => {
                    // A failed run never replaces a working output.
                    let failed = crate::tools::install::free_dir(&dxmod.join(crate::install::REPLACED_DIR).join(
                        format!("{} failed {}", target.mod_name.as_deref().unwrap_or("overwrite"), stamp_now()),
                    ));
                    let how = exit_text(&spec.name, exit.exit_code, exit.crashed).unwrap_or_default();
                    let outcome = settle_failed(st, &target.dir, target.mod_name.is_some(), previous, &failed);
                    match &outcome {
                        Ok(n) => self.log(&format!("tools: {}: failed run, {n} files set aside in {}", spec.id, failed.display())),
                        Err((e, left)) => self.log(&format!(
                            "tools: {}: failed run not fully set aside in {}: {e}; previous output left in {left:?}",
                            spec.id,
                            failed.display()
                        )),
                    }
                    let message = failed_run_message(&how, target, previous, st, &failed, &outcome, before);
                    settled = Some((Vec::new(), Vec::new(), message));
                }
                Some(p) if !produced => {
                    // Anything the tool wrote straight into the emptied mod is counted first.
                    let (new, changed) = diff_files(before, &snapshot_files(&target.dir));
                    restore_previous(p, &target.dir)?;
                    let mut msg = run_message(&spec.name, exit.exit_code, &target.label, &new, &changed);
                    msg.push_str(&format!(" Прежний вывод остался в {} без изменений.", target.label));
                    settled = Some((new, changed, msg));
                }
                _ => {
                    let backup = dxmod.join(crate::install::REPLACED_DIR).join(format!(
                        "{} {}",
                        target.mod_name.as_deref().unwrap_or("overwrite"),
                        stamp_now()
                    ));
                    std::fs::create_dir_all(&target.dir).map_err(|e| io_err(&target.dir, &e))?;
                    let merged = merge_into(st, &target.dir, &backup)?;
                    if let Some(p) = previous {
                        extra = format!(
                            " Прежний вывод мода перенесён в {} (dyndolod.info советует убирать старый \
                             вывод перед новой генерацией).",
                            p.display()
                        );
                    } else if backup.is_dir() {
                        extra = format!(" Заменённые файлы сохранены в {}.", backup.display());
                    }
                    self.log(&format!(
                        "tools: {}: {} files moved from {} into {} ({} replaced)",
                        spec.id,
                        merged.moved,
                        st.display(),
                        target.dir.display(),
                        merged.replaced.len()
                    ));
                    replaced = merged.replaced;
                }
            }
        }
        let (new, changed, settled_message) = match settled {
            Some((new, changed, message)) => (new, changed, Some(message)),
            None => {
                let after = snapshot_files(&target.dir);
                let (new, mut changed) = diff_files(before, &after);
                // A replaced file is changed even when its size and time happen to match.
                for r in replaced {
                    if !changed.iter().any(|c| eq_fold(c, &r)) && !new.iter().any(|n| eq_fold(n, &r)) {
                        changed.push(r);
                    }
                }
                changed.sort();
                (new, changed, None)
            }
        };
        // Read the list again: the output mod may have new plugins.
        let sid = exit.session_id;
        self.with_session_mut(|s| {
            if s.id != sid {
                return Ok(());
            }
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            if let Some(m) = &target.mod_name
                && let Some(e) = s.profile.mods.iter().find(|x| eq_fold(&x.name, m))
                && let Some(p) = &e.path
            {
                s.quick
                    .insert(fold_case(m).into_owned(), crate::install::quick_info(p));
            }
            s.generation += 1;
            s.sizes_done = false;
            s.rebuild_plugins();
            Ok(())
        })?;
        lock(&self.size_cache).remove(&target.dir);
        let message = match settled_message {
            Some(m) => m,
            None => run_message(&spec.name, exit.exit_code, &target.label, &new, &changed) + &extra,
        };
        Ok((new, changed, message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesis_profiles_get_the_data_folder_and_keep_their_format() {
        let text = "{\r\n  \"Version\": 2,\r\n  \"Profiles\": [\r\n    {\r\n      \"$type\": \"P\",\r\n      \"TargetRelease\": \"SkyrimSE\",\r\n      \"DataPathOverride\": null,\r\n      \"X\": 1\r\n    },\r\n    {\r\n      \"$type\": \"P\",\r\n      \"TargetRelease\": \"Fallout4\",\r\n      \"DataPathOverride\": null\r\n    }\r\n  ],\r\n  \"DotNetPathOverride\": \"\"\r\n}";
        let data = Path::new(r"D:\I\Stock Game\Data");
        let (out, without) = synthesis_fill_data(text, data).unwrap();
        assert!(without.is_empty());
        assert!(out.contains("\"DataPathOverride\": \"D:\\\\I\\\\Stock Game\\\\Data\",\r\n      \"X\": 1"), "{out}");
        assert!(out.contains("\"TargetRelease\": \"Fallout4\",\r\n      \"DataPathOverride\": null"), "{out}");
        assert_eq!(out.len(), text.len() - 4 + r#""D:\\I\\Stock Game\\Data""#.len());
        assert!(synthesis_fill_data(&out, data).is_none(), "a set value is never touched");
        assert!(synthesis_fill_data("{\"Profiles\": []}", data).is_none());
        assert!(synthesis_fill_data("not json", data).is_none());
    }

    #[test]
    fn a_profile_without_the_key_never_shifts_the_edit_to_another_profile() {
        // Profile 0 (Fallout 4) has no DataPathOverride; profile 1 (Skyrim) has it; a patcher of
        // profile 2 has a same-named key deeper down; profile 3 is Skyrim without the key.
        let text = r#"{"Profiles": [
  {"Nickname": "F4", "TargetRelease": "Fallout4"},
  {"Nickname": "SE", "TargetRelease": "SkyrimSE", "DataPathOverride": null},
  {"Nickname": "SE2", "TargetRelease": "SkyrimSE", "DataPathOverride": "E:\\Keep",
   "Groups": [{"Patchers": [{"DataPathOverride": null}]}]},
  {"Nickname": "SE3", "TargetRelease": "SkyrimSE"}
]}"#;
        let (out, without) = synthesis_fill_data(text, Path::new(r"D:\G\Data")).unwrap();
        assert_eq!(without, ["SE3"], "reported, left alone");
        let v: Value = serde_json::from_str(&out).unwrap();
        let old: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["Profiles"][1]["DataPathOverride"], r"D:\G\Data");
        for i in [0usize, 2, 3] {
            assert_eq!(v["Profiles"][i], old["Profiles"][i], "profile {i} unchanged");
        }
        assert_eq!(v["Profiles"][2]["Groups"][0]["Patchers"][0]["DataPathOverride"], Value::Null);
    }

    #[test]
    fn pandora_output_is_changed_in_the_skyrim_section_only() {
        use crate::tools::jsonedit::{Step, edit_checked};
        let t = "{\n  \"games\": {\n    \"Fallout4\": {\"outputPath\": \"F:\\\\out\"},\n    \"SkyrimSE\": {\n      \"gameDataPath\": \"D:\\\\G\\\\Data\",\n      \"outputPath\": \"D:\\\\G\\\\Data\"\n    }\n  }\n}";
        let p = vec![Step::Key("games"), Step::Key("SkyrimSE"), Step::Key("outputPath")];
        let out = edit_checked(t, &[(p, Value::String(r"D:\M\Pandora_Output".into()))]).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["games"]["Fallout4"]["outputPath"], r"F:\out");
        assert_eq!(v["games"]["SkyrimSE"]["outputPath"], r"D:\M\Pandora_Output");
        assert_eq!(v["games"]["SkyrimSE"]["gameDataPath"], r"D:\G\Data");
    }

    #[test]
    fn bodyslide_output_is_set_in_every_form_of_config_xml() {
        let v = r"D:\I\mods\Bodyslide Output\";
        // The element with a value (BOM and CRLF kept, nothing else changes).
        let t = "\u{feff}<Config>\r\n    <GameDataPath>D:\\I\\Stock Game\\Data\\</GameDataPath>\r\n    <OutputDataPath>D:\\I\\Stock Game\\Data\\</OutputDataPath>\r\n</Config>\r\n";
        let n = bodyslide_set_output(t, v).unwrap();
        assert_eq!(n, t.replace(r"<OutputDataPath>D:\I\Stock Game\Data\<", &format!("<OutputDataPath>{v}<")));
        // Empty, self-closing, missing (inserted after GameDataPath with its indentation).
        let e = "<Config>\n  <GameDataPath>D:\\G\\</GameDataPath>\n  <OutputDataPath></OutputDataPath>\n</Config>";
        assert!(bodyslide_set_output(e, v).unwrap().contains(&format!("<OutputDataPath>{v}</OutputDataPath>")));
        let s = "<Config>\n  <GameDataPath>D:\\G\\</GameDataPath>\n  <OutputDataPath/>\n</Config>";
        assert_eq!(
            bodyslide_set_output(s, v).unwrap(),
            format!("<Config>\n  <GameDataPath>D:\\G\\</GameDataPath>\n  <OutputDataPath>{v}</OutputDataPath>\n</Config>")
        );
        let m = "<Config>\r\n\t<GameDataPath>D:\\G\\</GameDataPath>\r\n</Config>";
        assert_eq!(
            bodyslide_set_output(m, v).unwrap(),
            format!("<Config>\r\n\t<GameDataPath>D:\\G\\</GameDataPath>\r\n\t<OutputDataPath>{v}</OutputDataPath>\r\n</Config>")
        );
        // XML special characters are escaped and read back.
        let amp = r"D:\Mods & Co\Out\";
        assert!(bodyslide_set_output(e, amp).unwrap().contains(r"D:\Mods &amp; Co\Out\"));
        assert_eq!(bodyslide_set_output("<Config></Config>", v), None, "nowhere to put it");
    }

    #[test]
    fn pandora_output_is_set_with_or_without_a_settings_file() {
        let data = Path::new(r"D:\I\Stock Game\Data");
        let out = Path::new(r"D:\I\mods\Pandora_Output OSTIM");
        // The owner's file: outputPath = the virtual Data; replaced in place.
        let t = "{\n  \"app\": {\n    \"theme\": 2\n  },\n  \"games\": {\n    \"SkyrimSE\": {\n      \"gameDataPath\": \"D:\\\\I\\\\Stock Game\\\\Data\",\n      \"outputPath\": \"D:\\\\I\\\\Stock Game\\\\Data\"\n    }\n  }\n}";
        let n = pandora_set_output(Some(t), data, out).unwrap();
        assert!(n.starts_with("{\n  \"app\": {\n    \"theme\": 2\n  },"), "{n}");
        let v: Value = serde_json::from_str(&n).unwrap();
        assert_eq!(v["games"]["SkyrimSE"]["outputPath"], out.display().to_string());
        assert_eq!(v["games"]["SkyrimSE"]["gameDataPath"], data.display().to_string());
        assert_eq!(v["app"]["theme"], 2);
        // No outputPath key, no Skyrim section: added, everything else kept.
        let n = pandora_set_output(Some("{\"app\": {\"theme\": 1}, \"games\": {}}"), data, out).unwrap();
        let v: Value = serde_json::from_str(&n).unwrap();
        assert_eq!(v["games"]["SkyrimSE"]["outputPath"], out.display().to_string());
        assert_eq!(v["app"]["theme"], 1);
        // No file: the Data folder and the output (what Pandora fills in from --tesv).
        let v: Value = serde_json::from_str(&pandora_set_output(None, data, out).unwrap()).unwrap();
        assert_eq!(v["games"]["SkyrimSE"]["gameDataPath"], data.display().to_string());
        assert_eq!(v["games"]["SkyrimSE"]["outputPath"], out.display().to_string());
        assert_eq!(pandora_set_output(Some("not json"), data, out), None);
    }

    #[test]
    fn a_changed_output_setting_is_said_with_its_backup() {
        assert_eq!(Pointed::Unchanged.note("Pandora"), None);
        let changed = Pointed::Changed {
            file: PathBuf::from(r"D:\I\mods\Pandora\Settings.json"),
            old: Some(PathBuf::from(r"D:\I\Stock Game\Data")),
            new: PathBuf::from(r"D:\I\overwrite"),
            backup: Some(PathBuf::from(r"D:\I\dxmod\backups\tools\t pandora\Settings.json")),
        };
        assert_eq!(
            changed.note("Pandora").unwrap(),
            "В собственных настройках Pandora (Settings.json) папка вывода теперь D:\\I\\overwrite (было: \
             D:\\I\\Stock Game\\Data): он пишет прямо в неё, а не через виртуальную Data, где перезаписал бы файлы \
             других модов. Копия прежнего файла — D:\\I\\dxmod\\backups\\tools\\t pandora\\Settings.json."
        );
        let created = Pointed::Changed {
            file: PathBuf::from(r"D:\I\mods\Pandora\Settings.json"),
            old: None,
            new: PathBuf::from(r"D:\I\mods\Out"),
            backup: None,
        };
        let n = created.note("Pandora").unwrap();
        assert!(n.contains("(раньше не была задана)") && n.ends_with("Файла не было, DXMod создал D:\\I\\mods\\Pandora\\Settings.json."), "{n}");
    }

    #[test]
    fn output_switches_go_before_the_unattended_ones_come() {
        let out = Path::new(r"D:\I\mods\Out");
        let u = "--auto_run|-ar --auto_close|-ac";
        // A lone trailing -o of the user's: removed alone; the added switches stay whole.
        let (args, removed) = run_arguments("--tesv:\"D:\\G\" -o", Some(out), Some(u));
        assert_eq!(args, "--tesv:\"D:\\G\" --auto_run --auto_close");
        assert_eq!(removed, ["-o"]);
        // Its value, when it has one, goes with it.
        let (args, removed) = run_arguments("-o D:\\Data --tesv:x", Some(out), Some(u));
        assert_eq!((args.as_str(), removed), ("--tesv:x --auto_run --auto_close", vec!["-o D:\\Data".to_string()]));
        // A button run: nothing added; another tool: nothing removed.
        assert_eq!(run_arguments("--tesv:x -o", Some(out), None), ("--tesv:x".to_string(), vec!["-o".to_string()]));
        assert_eq!(run_arguments("-o x -sse", None, None), ("-o x -sse".to_string(), Vec::new()));
    }

    /// Every Russian text in the sources of the tools has single spaces only (a lost `\` line
    /// continuation leaves the next line's indentation inside the string).
    #[test]
    fn no_russian_text_has_a_double_space() {
        let sources = [
            ("tools.rs", include_str!("../tools.rs")),
            ("tools/run.rs", include_str!("run.rs")),
            ("tools/detect.rs", include_str!("detect.rs")),
            ("tools/guard.rs", include_str!("guard.rs")),
            ("tools/pandora.rs", include_str!("pandora.rs")),
            ("tools/synthesis.rs", include_str!("synthesis.rs")),
            ("tools/install.rs", include_str!("install.rs")),
            ("tools/dotnet.rs", include_str!("dotnet.rs")),
            ("tools/args.rs", include_str!("args.rs")),
            ("tools/overwrites.rs", include_str!("overwrites.rs")),
            ("tools/latest.rs", include_str!("latest.rs")),
            ("tools/store.rs", include_str!("store.rs")),
            ("tools/registry.rs", include_str!("registry.rs")),
            ("launch.rs", include_str!("../launch.rs")),
        ];
        let mut bad = Vec::new();
        for (name, src) in sources {
            for (i, line) in src.lines().enumerate() {
                let t = line.trim_start();
                let russian = t.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
                if russian && !t.starts_with("//") && t.contains("  ") {
                    bad.push(format!("{name}:{}: {t}", i + 1));
                }
            }
        }
        assert!(bad.is_empty(), "double spaces in Russian text:\n{}", bad.join("\n"));
        // And the strings themselves (the problem that lost its continuations).
        for s in [
            Pointed::Changed {
                file: PathBuf::from(r"D:\I\Settings.json"),
                old: None,
                new: PathBuf::from(r"D:\I\o"),
                backup: None,
            }
            .note("Pandora")
            .unwrap(),
            guard_message(
                "Pandora",
                &GuardFound {
                    changed: vec![Hit { name: "A".into(), rel: "a".into() }],
                    gone: vec![Hit { name: "B".into(), rel: "b".into() }],
                    overwrite: vec![Hit { name: OVERWRITE_NAME.into(), rel: "c".into() }],
                },
                None,
            )
            .unwrap(),
        ] {
            assert!(!s.contains("  "), "{s}");
        }
    }

    #[test]
    fn unattended_switches_are_added_once() {
        let s = "--auto_run|-ar --auto_close|-ac";
        assert_eq!(with_unattended("", s), "--auto_run --auto_close");
        assert_eq!(with_unattended("--tesv:\"D:\\G\"", s), "--tesv:\"D:\\G\" --auto_run --auto_close");
        assert_eq!(with_unattended("-AR --tesv x", s), "-AR --tesv x --auto_close", "an alias in any case counts");
        assert_eq!(with_unattended("--auto_run --auto_close", s), "--auto_run --auto_close");
    }

    #[test]
    fn the_guard_message_says_where_the_copy_is() {
        let hit = |m: &str, f: &str| Hit { name: m.into(), rel: f.into() };
        let found = GuardFound {
            changed: vec![hit("Horsepower", r"meshes\h.hkx"), hit("Precision Creatures", r"meshes\v.hkx")],
            gone: Vec::new(),
            overwrite: vec![hit(OVERWRITE_NAME, "Engine.log")],
        };
        assert_eq!(
            guard_message("Pandora", &found, None).unwrap(),
            "Внимание: за время работы Pandora изменились 2 файла в других модах: Horsepower (1), Precision \
             Creatures (1). Копии их прежнего вида у DXMod нет. Полный список — в dxmod.log. Ещё в overwrite за \
             время запуска появился или изменился 1 файл."
        );
        let entry = |m: &str, f: &str| guard::BackupEntry { mod_name: m.into(), file: f.into(), size: 1 };
        let man = BackupManifest {
            tool: "pandora".into(),
            at: "t".into(),
            files: vec![entry("Horsepower", r"MESHES\h.hkx"), entry("Precision Creatures", r"meshes\v.hkx")],
        };
        let dir = PathBuf::from(r"D:\I\dxmod\backups\tools\pandora-t");
        let b = Some((dir.clone(), man));
        let only = GuardFound { changed: found.changed.clone(), ..GuardFound::default() };
        let m = guard_message("Pandora", &only, b.as_ref()).unwrap();
        assert!(m.contains(&format!("Их копия до запуска — в {}.", dir.display())), "{m}");
        let mut more = only;
        more.changed.push(hit("Other", "x.esp"));
        assert!(guard_message("Pandora", &more, b.as_ref()).unwrap().contains("Копия 2 из них до запуска — в "));
        assert_eq!(guard_message("Pandora", &GuardFound::default(), b.as_ref()), None);
        // The timeline detail lists the files.
        let d = timeline_detail("msg", &more);
        assert_eq!(d, "msg\nФайлы других модов:\n• Horsepower: meshes\\h.hkx\n• Precision Creatures: meshes\\v.hkx\n• Other: x.esp");
        assert_eq!(timeline_detail("msg", &GuardFound::default()), "msg");
    }

    #[test]
    fn previous_output_moves_aside_and_comes_back() {
        let base = std::env::temp_dir().join(format!("dxmod-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (m, to) = (base.join("DynDOLOD_Output"), base.join(r"replaced\DynDOLOD_Output t"));
        std::fs::create_dir_all(m.join(r"meshes\lod")).unwrap();
        std::fs::write(m.join("meta.ini"), "meta").unwrap();
        std::fs::write(m.join("DynDOLOD.esp"), "old").unwrap();
        std::fs::write(m.join(r"meshes\lod\a.nif"), "a").unwrap();
        let moved = move_aside(&m, &to).unwrap().unwrap();
        assert_eq!(moved, to);
        let left: Vec<String> = snapshot_files(&m).into_values().map(|(r, _)| r).collect();
        assert_eq!(left, ["meta.ini"], "only meta.ini stays");
        assert!(to.join(r"meshes\lod\a.nif").is_file());
        assert!(move_aside(&m, &base.join("x")).unwrap().is_none(), "nothing left to move");
        // A file the tool wrote meanwhile is never overwritten; the rest comes back.
        std::fs::write(m.join("DynDOLOD.esp"), "new").unwrap();
        restore_previous(&to, &m).unwrap();
        assert_eq!(std::fs::read_to_string(m.join("DynDOLOD.esp")).unwrap(), "new");
        assert!(m.join(r"meshes\lod\a.nif").is_file());
        assert_eq!(std::fs::read_to_string(to.join("DynDOLOD.esp")).unwrap(), "old", "kept where it was");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_failed_run_is_set_aside_whole() {
        assert!(!run_failed(Some(0), false));
        assert!(run_failed(Some(1), false) && run_failed(None, false) && run_failed(Some(0), true));
        assert_eq!(exit_text("TexGen", Some(0), false), None);
        assert_eq!(exit_text("TexGen", Some(2), false).as_deref(), Some("TexGen завершился с кодом 2"));
        assert_eq!(exit_text("TexGen", Some(-1073741819), true).as_deref(), Some("TexGen завершился аварийно"));
        let base = std::env::temp_dir().join(format!("dxmod-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let w = |p: PathBuf, t: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        let (st, m, failed) = (base.join("staging"), base.join("TexGen_Output"), base.join(r"replaced\TexGen_Output failed t"));
        // First run (the mod held only meta.ini): the staging output and what the tool wrote
        // straight into the mod are both set aside; the mod is as before the run.
        w(st.join(r"textures\a.dds"), "partial a");
        w(st.join("TexGen.log"), "log");
        w(m.join("meta.ini"), "meta");
        w(m.join(r"textures\direct.dds"), "direct");
        assert_eq!(set_aside_failed(&st, &m, true, None, &failed).unwrap(), 3);
        let left: Vec<String> = snapshot_files(&m).into_values().map(|(r, _)| r).collect();
        assert_eq!(left, ["meta.ini"]);
        assert!(snapshot_files(&st).is_empty());
        assert_eq!(std::fs::read_to_string(failed.join(r"textures\a.dds")).unwrap(), "partial a");
        assert_eq!(
            std::fs::read_to_string(failed.join(WRITTEN_INTO_MOD).join(r"textures\direct.dds")).unwrap(),
            "direct"
        );
        // With a previous output moved aside: it comes back whole.
        let prev = base.join(r"replaced\TexGen_Output t");
        w(prev.join(r"textures\old.dds"), "old");
        w(st.join(r"textures\b.dds"), "partial b");
        let failed2 = base.join(r"replaced\TexGen_Output failed t2");
        assert_eq!(set_aside_failed(&st, &m, true, Some(&prev), &failed2).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(m.join(r"textures\old.dds")).unwrap(), "old");
        assert!(!prev.exists(), "the moved-aside folder is gone once restored");
        assert!(failed2.join(r"textures\b.dds").is_file());
        // Overwrite (not a mod): nothing of it is moved.
        let ow = base.join("overwrite");
        w(ow.join("other.esp"), "someone else's");
        w(st.join("c.dds"), "partial c");
        assert_eq!(set_aside_failed(&st, &ow, false, None, &base.join("f3")).unwrap(), 1);
        assert!(ow.join("other.esp").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_set_aside_that_stops_partway_still_brings_the_previous_output_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = std::env::temp_dir().join(format!("dxmod-failed-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let w = |p: PathBuf, t: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        // Held by another program: it can be neither moved nor copied.
        let hold = |p: &Path| std::fs::OpenOptions::new().read(true).share_mode(0).open(p).unwrap();
        let read = |p: PathBuf| std::fs::read_to_string(p).ok();
        let st = base.join("staging");
        let m = base.join("DynDOLOD_Output");
        let prev = base.join(r"replaced\DynDOLOD_Output t");
        let target = Target { dir: m.clone(), label: "«DynDOLOD_Output»".into(), mod_name: Some("DynDOLOD_Output".into()) };
        w(m.join("meta.ini"), "meta");
        w(prev.join("DynDOLOD.esp"), "previous");
        w(prev.join(r"textures\lod.dds"), "previous lod");
        w(st.join("DynDOLOD.esp"), "partial");
        w(st.join("locked.log"), "held");
        let before = snapshot_files(&m);

        // A locked file in the new output: the set-aside stops, the previous output comes back.
        let failed = base.join(r"replaced\DynDOLOD_Output failed t1");
        let outcome = {
            let _held = hold(&st.join("locked.log"));
            settle_failed(&st, &m, true, Some(&prev), &failed)
        };
        let (e, left) = outcome.as_ref().unwrap_err();
        assert!(e.0.contains("locked.log"), "{e}");
        assert_eq!(left, &None);
        assert_eq!(read(m.join("DynDOLOD.esp")).as_deref(), Some("previous"));
        assert_eq!(read(m.join(r"textures\lod.dds")).as_deref(), Some("previous lod"));
        assert!(!prev.exists(), "everything came back");
        assert_eq!(read(failed.join("DynDOLOD.esp")).as_deref(), Some("partial"));
        assert!(st.join("locked.log").is_file(), "left where it was");
        let msg = failed_run_message("DynDOLOD завершился с кодом 1", &target, Some(&prev), &st, &failed, &outcome, &before);
        assert!(msg.starts_with("DynDOLOD завершился с кодом 1, поэтому его вывод не принят, но убрать его целиком не удалось: "), "{msg}");
        assert!(msg.contains("Прежний вывод возвращён в «DynDOLOD_Output»."), "{msg}");
        assert!(msg.contains(&*failed.display().to_string()) && msg.contains(&*st.display().to_string()), "{msg}");

        // The previous output is held too: what cannot come back is named by its exact folder.
        assert_eq!(move_aside(&m, &prev).unwrap().as_deref(), Some(prev.as_path()));
        let failed2 = base.join(r"replaced\DynDOLOD_Output failed t2");
        let outcome = {
            let _a = hold(&st.join("locked.log"));
            let _b = hold(&prev.join("DynDOLOD.esp"));
            settle_failed(&st, &m, true, Some(&prev), &failed2)
        };
        let (_, left) = outcome.as_ref().unwrap_err();
        assert_eq!(left.as_deref(), Some(prev.as_path()));
        assert_eq!(read(prev.join("DynDOLOD.esp")).as_deref(), Some("previous"), "nothing lost");
        let msg = failed_run_message("DynDOLOD завершился аварийно", &target, Some(&prev), &st, &failed2, &outcome, &before);
        assert!(
            msg.contains(&format!("Прежний вывод вернуть целиком не удалось: он (или его часть) лежит в {}", prev.display())),
            "{msg}"
        );

        // Overwrite is never emptied: the message compares it with the snapshot of the run start.
        let ow = Target { dir: base.join("overwrite"), label: "overwrite".into(), mod_name: None };
        w(ow.dir.join("other.esp"), "someone else's");
        let ow_before = snapshot_files(&ow.dir);
        let ok: Result<usize, (AppError, Option<PathBuf>)> = Ok(0);
        let msg = failed_run_message("xLODGen завершился с кодом 1", &ow, None, &st, &failed2, &ok, &ow_before);
        assert!(msg.contains("Overwrite не изменён.") && msg.ends_with("Файлов этот запуск не оставил."), "{msg}");
        w(ow.dir.join(r"meshes\written.nif"), "through the VFS");
        let msg = failed_run_message("xLODGen завершился с кодом 1", &ow, None, &st, &failed2, &ok, &ow_before);
        assert!(!msg.contains("не изменён"), "{msg}");
        assert!(msg.contains(r"появились, изменились или пропали файлы (1): meshes\written.nif; DXMod их не трогал."), "{msg}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn diff_and_merge() {
        let base = std::env::temp_dir().join(format!("dxmod-tools-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (from, to, backup) = (base.join("from"), base.join("to"), base.join("backup"));
        let w = |p: PathBuf, t: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        w(to.join(r"meshes\a.nif"), "old a");
        w(to.join(r"meshes\same.nif"), "same");
        w(to.join("keep.txt"), "keep");
        let before = snapshot_files(&to);
        w(from.join(r"meshes\a.nif"), "new a");
        w(from.join(r"meshes\same.nif"), "same");
        w(from.join(r"textures\b.dds"), "b");
        w(from.join("DynDOLOD.esp"), "esp");
        let merged = merge_into(&from, &to, &backup).unwrap();
        assert_eq!(merged.moved, 3, "the identical file is not moved");
        assert_eq!(merged.replaced, [r"meshes\a.nif"]);
        assert_eq!(std::fs::read_to_string(to.join(r"meshes\a.nif")).unwrap(), "new a");
        assert_eq!(std::fs::read_to_string(backup.join(r"meshes\a.nif")).unwrap(), "old a");
        assert!(to.join("keep.txt").is_file(), "nothing is deleted");
        assert!(snapshot_files(&from).is_empty());
        let (new, _) = diff_files(&before, &snapshot_files(&to));
        assert_eq!(new, ["DynDOLOD.esp", r"textures\b.dds"]);
        // Same size: the time may or may not differ on a fast disk; the merge knows.
        let changed = merged.replaced.clone();
        let mut longer = before.clone();
        longer.get_mut(r"meshes\a.nif").unwrap().1.0 = 99;
        assert_eq!(diff_files(&longer, &snapshot_files(&to)).1, [r"meshes\a.nif"], "a size change is a change");
        assert!(same_content(&to.join("keep.txt"), &to.join("keep.txt")));
        assert!(!same_content(&to.join("keep.txt"), &to.join(r"meshes\a.nif")));
        let msg = run_message("DynDOLOD", Some(0), "«DynDOLOD_Output»", &new, &changed);
        assert_eq!(msg, "DynDOLOD: создан DynDOLOD.esp в «DynDOLOD_Output» (2 новых файла, 1 изменённый).");
        let msg = run_message("SSEEdit", Some(1), "overwrite", &[], &[]);
        assert_eq!(msg, "SSEEdit завершился с кодом 1. SSEEdit: новых и изменённых файлов в overwrite нет.");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dotnet_environment_keeps_everything_on_the_build_drive() {
        let root = Path::new(r"D:\I\tools\dotnet");
        let home = DotnetHome::new(root);
        let env = dotnet_env(&home, Some(root), Some(std::ffi::OsStr::new(r"C:\Program Files\dotnet;C:\W")));
        let get = |k: &str| env.iter().find(|(a, _)| a == k).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!(get("DOTNET_ROOT").as_deref(), Some(r"D:\I\tools\dotnet"));
        assert_eq!(get("PATH").as_deref(), Some(r"D:\I\tools\dotnet;C:\Program Files\dotnet;C:\W"));
        // Every folder NuGet, MSBuild and Synthesis write to (Microsoft's defaults are on C:).
        for (k, want) in [
            ("NUGET_PACKAGES", r"D:\I\tools\dotnet\.nuget\packages"),
            ("NUGET_HTTP_CACHE_PATH", r"D:\I\tools\dotnet\.nuget\v3-cache"),
            ("NUGET_PLUGINS_CACHE_PATH", r"D:\I\tools\dotnet\.nuget\plugins-cache"),
            ("NUGET_SCRATCH", r"D:\I\tools\dotnet\temp\NuGetScratch"),
            ("TEMP", r"D:\I\tools\dotnet\temp"),
            ("TMP", r"D:\I\tools\dotnet\temp"),
            ("APPDATA", r"D:\I\tools\dotnet\home\AppData\Roaming"),
            ("LOCALAPPDATA", r"D:\I\tools\dotnet\home\AppData\Local"),
            ("DOTNET_CLI_HOME", r"D:\I\tools\dotnet\.home"),
        ] {
            assert_eq!(get(k).as_deref(), Some(want), "{k}");
        }
        // A system SDK: the same folders, PATH untouched.
        let sys = dotnet_env(&home, None, None);
        assert!(sys.iter().all(|(k, _)| k != "PATH" && k != "DOTNET_ROOT"));
        assert!(sys.iter().any(|(k, _)| k == "NUGET_HTTP_CACHE_PATH"));
    }
}
