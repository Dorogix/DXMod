//! Removing DXMod: only the files listed in `uninstall.json`, our shortcuts, the
//! «Программы и компоненты» entry and the `nxm://` handler when it runs this DXMod ([`crate::nxm`]:
//! the one DXMod replaced comes back); `dxmod-data` only when the user said so. Folders left empty
//! go too. Anything else in the folder stays, and mod builds or games are never touched (a
//! folder inside `dxmod-data` that looks like a mod build is kept even then).
//!
//! The uninstaller is a copy of the setup inside the program folder and cannot delete itself
//! while running: [`SelfDelete`] is handed back, and at exit a detached `cmd /c` waits for the
//! process to end, deletes the exe and removes the folder if it is empty then.

use std::fs;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::check::inside_build;
use crate::env::SetupEnv;
use crate::install::{clean_temp_names, io_reason, remove_file_force};
use crate::manifest;
use crate::model::UninstallResult;
use crate::nxm;
use crate::paths::{fold, is_same_or_inside, same_path};
use crate::payload::{DATA_DIR, MANIFEST, UNINSTALLER};
use crate::registry;
use crate::shortcuts::{self, SHORTCUT_NAME};
use crate::system;

/// The running uninstaller, to be deleted after the process exits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfDelete {
    pub exe: PathBuf,
    pub dir: PathBuf,
}

/// What [`uninstall`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub result: UninstallResult,
    pub self_delete: Option<SelfDelete>,
}

/// Removes DXMod from `dir`. `Err` is the Russian reason nothing was done.
pub fn uninstall(dir: &Path, env: &SetupEnv, keep_data: bool) -> Result<Removal, String> {
    let mut result = UninstallResult { removed_files: 0, kept_data: keep_data, leftovers: Vec::new(), nxm: None };
    if !dir.exists() {
        // The folder is gone already: only the entry, the shortcuts and the links are left to clean.
        drop_shortcuts(dir, env, &[], &mut result.leftovers);
        release_nxm(dir, env, &nxm::Saved::Nothing, &mut result);
        drop_registry(dir, env, &mut result.leftovers);
        return Ok(Removal { result, self_delete: None });
    }
    let list = manifest::read(dir).map_err(|_| {
        format!(
            "В папке «{}» нет списка установленных файлов (uninstall.json) — DXMod не удаляет файлы наугад. \
             Удалите папку вручную.",
            dir.display()
        )
    })?;
    let running = system::running_from(dir, &list.exe_names());
    if !running.is_empty() {
        return Err("DXMod запущен — закройте его и нажмите «Удалить» снова.".into());
    }
    // What the links ran before DXMod: read now, `dxmod-data` may go below.
    let saved_nxm = nxm::read_saved(dir);

    let files = list.safe_files();
    let mut self_delete = None;
    for rel in &files {
        let path = dir.join(rel);
        if same_path(&path, &env.own_exe) {
            self_delete = Some(SelfDelete { exe: path, dir: dir.to_path_buf() });
            result.removed_files += 1;
            continue;
        }
        match fs::symlink_metadata(&path) {
            Err(_) => continue,
            Ok(m) if m.is_dir() => continue,
            Ok(_) => {}
        }
        match remove_file_force(&path) {
            Ok(()) => result.removed_files += 1,
            Err(_) => result.leftovers.push(path.to_string_lossy().into_owned()),
        }
    }
    clean_temp_names(dir, &files);
    clean_temp_names(dir, &[MANIFEST.to_string()]);

    drop_shortcuts(dir, env, &list.shortcuts, &mut result.leftovers);
    release_nxm(dir, env, &saved_nxm, &mut result);
    if keep_data && result.nxm.is_some() {
        // The record describes a handler that is not DXMod's any more (as the app's «off» does).
        let _ = remove_file_force(&dir.join(DATA_DIR).join(nxm::RECORD_FILE));
    }
    if !keep_data {
        remove_tree(&dir.join(DATA_DIR), dir, &mut result.leftovers);
    }
    drop_registry(dir, env, &mut result.leftovers);
    if remove_file_force(&dir.join(MANIFEST)).is_err() {
        result.leftovers.push(dir.join(MANIFEST).to_string_lossy().into_owned());
    }

    // Folders of the listed files, deepest first, then the program folder itself.
    let mut dirs: Vec<PathBuf> = Vec::new();
    for rel in &files {
        let mut d = dir.join(rel);
        while let Some(parent) = d.parent() {
            if !is_same_or_inside(parent, dir) || same_path(parent, dir) {
                break;
            }
            if !dirs.iter().any(|x| same_path(x, parent)) {
                dirs.push(parent.to_path_buf());
            }
            d = parent.to_path_buf();
        }
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = fs::remove_dir(&d);
    }
    if self_delete.is_none() {
        let _ = fs::remove_dir(dir);
    }
    Ok(Removal { result, self_delete })
}

/// Removes our shortcuts: the ones the list names (when unchanged or still pointing here) and
/// «DXMod» on the desktop and in «Пуск» when it points into `dir`.
fn drop_shortcuts(dir: &Path, env: &SetupEnv, listed: &[manifest::ShortcutRecord], leftovers: &mut Vec<String>) {
    let mut candidates: Vec<(PathBuf, Option<String>)> =
        listed.iter().map(|s| (PathBuf::from(&s.path), Some(s.sha256.clone()))).collect();
    for base in [&env.desktop, &env.programs].into_iter().flatten() {
        let p = base.join(SHORTCUT_NAME);
        if !candidates.iter().any(|(c, _)| same_path(c, &p)) {
            candidates.push((p, None));
        }
    }
    for (path, sha) in candidates {
        if path.is_file()
            && fold(&path.to_string_lossy()).ends_with(".lnk")
            && shortcuts::is_ours(&path, dir, sha.as_deref())
            && remove_file_force(&path).is_err()
        {
            leftovers.push(path.to_string_lossy().into_owned());
        }
    }
}

/// The `nxm://` handler: back to the one DXMod replaced, or away, when it runs from `dir`.
fn release_nxm(dir: &Path, env: &SetupEnv, saved: &nxm::Saved, result: &mut UninstallResult) {
    match nxm::release(dir, env, saved) {
        Ok(outcome) => result.nxm = outcome,
        Err(why) => result.leftovers.push(format!("ссылки nxm: {why}")),
    }
}

/// Removes the «Программы и компоненты» entry when it is this folder's.
fn drop_registry(dir: &Path, env: &SetupEnv, leftovers: &mut Vec<String>) {
    if let Some((reg_dir, _)) = registry::read_installed(env)
        && same_path(Path::new(&reg_dir), dir)
        && let Err(e) = registry::delete(env)
    {
        leftovers.push(format!("запись «DXMod» в «Программы и компоненты» ({})", io_reason(&e)));
    }
}

/// Removes the folder `root` (inside `within`) and everything in it, never following links and
/// never entering a mod build; what cannot be removed goes to `leftovers`.
pub fn remove_tree(root: &Path, within: &Path, leftovers: &mut Vec<String>) {
    if !is_same_or_inside(root, within) || same_path(root, within) {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(root) else {
        return;
    };
    if meta.file_type().is_symlink() || is_reparse(&meta) {
        // A link (or junction): remove the link only.
        let r = if meta.is_dir() { fs::remove_dir(root) } else { fs::remove_file(root) };
        if r.is_err() {
            leftovers.push(root.to_string_lossy().into_owned());
        }
        return;
    }
    if !meta.is_dir() {
        if remove_file_force(root).is_err() {
            leftovers.push(root.to_string_lossy().into_owned());
        }
        return;
    }
    if looks_like_build(root) {
        leftovers.push(root.to_string_lossy().into_owned());
        return;
    }
    if let Ok(rd) = fs::read_dir(root) {
        for entry in rd.flatten() {
            remove_tree(&entry.path(), within, leftovers);
        }
    }
    if fs::remove_dir(root).is_err() && !leftovers.iter().any(|l| is_same_or_inside(Path::new(l), root)) {
        leftovers.push(root.to_string_lossy().into_owned());
    }
}

fn looks_like_build(d: &Path) -> bool {
    inside_build(d).is_some_and(|b| same_path(&b, d))
}

fn is_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// The `cmd /c` line that, after this process ends, deletes `files`, removes the folders
/// `trees` (whole) and then `dirs` (only when empty). It retries for about 40 seconds.
pub fn cleanup_script(files: &[PathBuf], trees: &[PathBuf], dirs: &[PathBuf]) -> Option<String> {
    let all = files.iter().chain(trees).chain(dirs);
    // `%` would be expanded by cmd and `"` cannot be quoted: such paths are left alone.
    if all.clone().any(|p| p.to_string_lossy().contains(['%', '"'])) || (files.is_empty() && trees.is_empty()) {
        return None;
    }
    let q = |p: &PathBuf| format!("\"{}\"", p.display());
    let mut body = vec!["ping -n 2 127.0.0.1 >nul".to_string()];
    for f in files {
        body.push(format!("del /f /q {} >nul 2>&1", q(f)));
    }
    for t in trees {
        body.push(format!("rmdir /s /q {} >nul 2>&1", q(t)));
    }
    let gone: String = files.iter().chain(trees).map(|p| format!("if not exist {} ", q(p))).collect();
    let mut finish: Vec<String> = dirs.iter().map(|d| format!("rmdir {} >nul 2>&1", q(d))).collect();
    finish.push("exit 0".into());
    Some(format!(
        "for /l %i in (1,1,40) do @({} & {gone}({}))",
        body.join(" & "),
        finish.join(" & ")
    ))
}

/// The hidden `cmd` that runs a [`cleanup_script`] (in System32, so it holds no folder of ours).
pub fn cleanup_command(script: &str) -> Command {
    let windows = system::system_dirs().0.into_iter().next().unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let system32 = windows.join("System32");
    let cmd = system32.join("cmd.exe");
    let mut c = Command::new(if cmd.is_file() { cmd } else { PathBuf::from("cmd.exe") });
    c.raw_arg(format!("/d /q /s /c \"{script}\""))
        .current_dir(if system32.is_dir() { system32 } else { std::env::temp_dir() })
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(system::CREATE_NO_WINDOW | 0x0000_0200);
    c
}

/// Starts the cleanup detached: it outlives the setup.
pub fn spawn_cleanup(script: &str) -> io::Result<()> {
    cleanup_command(script).spawn().map(|_| ())
}

/// The uninstaller's own name (for the mode check).
pub fn is_uninstaller_name(exe: &Path) -> bool {
    exe.file_name().is_some_and(|n| fold(&n.to_string_lossy()) == fold(UNINSTALLER))
}
