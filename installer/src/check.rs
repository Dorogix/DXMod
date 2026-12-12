//! `checkDir`: can DXMod go into this folder? The folder is normalized first; then, in order:
//! the drive (missing, network, CD/DVD), system folders (Windows; Program Files of the system
//! drive — they need administrator rights, the setup runs without), a file of that name, a mod
//! build or a game around it, files of someone else with the names DXMod writes (a folder
//! without our `uninstall.json`: they would be replaced now and deleted by the removal later),
//! the right to write (a temporary file in the nearest existing folder), free space. Warnings: the folder is not empty, DXMod is already there. `running`:
//! a program of DXMod runs from that folder right now.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::manifest;
use crate::model::DirCheck;
use crate::paths::{self, fold, human_size, is_same_or_inside, nearest_existing};
use crate::payload::{MAIN_EXE, MANIFEST};
use crate::system::{self, DriveKind};

/// Room kept for `dxmod-data` (settings, window cache) on top of the program files.
pub const DATA_MARGIN: u64 = 256 * 1024 * 1024;

/// What the check asks the system; tests replace parts of it.
pub trait Probe {
    fn drive_kind(&self, letter: char) -> DriveKind {
        system::drive_kind(letter)
    }
    fn free_bytes(&self, existing: &Path) -> Option<u64> {
        system::free_bytes(existing)
    }
    fn running_from(&self, dir: &Path, exe_names: &[String]) -> bool {
        !system::running_from(dir, exe_names).is_empty()
    }
    /// (Windows folders, folders that need administrator rights).
    fn system_dirs(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        system::system_dirs()
    }
    fn system_drive(&self) -> char {
        system::system_drive()
    }
}

/// The real system.
pub struct RealProbe;
impl Probe for RealProbe {}

/// What the folder is checked against.
pub struct CheckCtx<'a> {
    /// Program files plus [`DATA_MARGIN`].
    pub need_bytes: u64,
    /// Update: DXMod stays in this folder (another folder is refused).
    pub update_dir: Option<&'a str>,
    /// Version of the installed DXMod (for «Здесь уже стоит DXMod …»).
    pub installed_version: Option<&'a str>,
    /// Programs of DXMod (`DXMod.exe`, helpers) that must not be running from the folder.
    pub exe_names: Vec<String>,
    /// Every relative name (with `\`) the setup writes into the folder: the payload, the
    /// uninstaller, `uninstall.json` ([`crate::install::payload_own_files`]).
    pub own_files: Vec<String>,
    pub probe: &'a dyn Probe,
}

/// How many clashing names the refusal lists.
const SHOWN_CLASHES: usize = 5;

/// Names of `own_files` that already exist in `dir` when the folder is not a DXMod install
/// (no `uninstall.json` of ours, not the folder of the update): someone else's files.
pub fn clashes(dir: &Path, own_files: &[String], update_dir: Option<&str>) -> Vec<String> {
    if !dir.is_dir()
        || manifest::read(dir).is_ok()
        || update_dir.is_some_and(|u| paths::same_path(dir, Path::new(u)))
    {
        return Vec::new();
    }
    own_files
        .iter()
        .filter(|rel| std::fs::symlink_metadata(dir.join(rel)).is_ok())
        .cloned()
        .collect()
}

/// The Russian refusal for [`clashes`].
pub fn clash_problem(names: &[String]) -> String {
    let mut shown = names.iter().take(SHOWN_CLASHES).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > SHOWN_CLASHES {
        shown.push_str(&format!(" и ещё {}", names.len() - SHOWN_CLASHES));
    }
    format!(
        "В папке уже есть файлы с теми же именами, что у DXMod: {shown} — выберите пустую папку или папку \
         прежней установки DXMod."
    )
}

/// Game executables: a folder with one of them is a game folder, not a place for DXMod.
const GAME_EXES: [&str; 5] = ["SkyrimSE.exe", "SkyrimVR.exe", "TESV.exe", "Skyrim.exe", "ModOrganizer.exe"];

/// The folder (or one above it) is a mod build of MO2 / DXMod or a game folder.
pub fn inside_build(dir: &Path) -> Option<PathBuf> {
    for d in dir.ancestors() {
        if !d.is_dir() {
            continue;
        }
        let looks = d.join("ModOrganizer.ini").is_file()
            || (d.join("mods").is_dir() && d.join("profiles").is_dir())
            || GAME_EXES.iter().any(|exe| d.join(exe).is_file());
        if looks {
            return Some(d.to_path_buf());
        }
    }
    None
}

/// Can the setup write into the existing folder `dir`? When `dir` is the install folder itself,
/// a temporary file is made there; when it is an existing folder above it, what the install
/// will do: a temporary subfolder with a file inside (some drive roots allow folders but not
/// files). Everything made is removed at once.
pub fn can_write(dir: &Path, is_target: bool) -> bool {
    static N: AtomicU32 = AtomicU32::new(0);
    let name = format!(".dxmod-setup-probe-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let write_file = |p: &Path| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)
            .and_then(|mut f| std::io::Write::write_all(&mut f, b"x"))
            .is_ok()
    };
    if is_target {
        let probe = dir.join(format!("{name}.tmp"));
        let ok = write_file(&probe);
        let _ = std::fs::remove_file(&probe);
        return ok;
    }
    let sub = dir.join(&name);
    if std::fs::create_dir(&sub).is_err() {
        return false;
    }
    let probe = sub.join("probe.tmp");
    let ok = write_file(&probe);
    let _ = std::fs::remove_file(&probe);
    let _ = std::fs::remove_dir(&sub);
    ok
}

/// `checkDir`.
pub fn check_dir(input: &str, ctx: &CheckCtx) -> DirCheck {
    let mut out = DirCheck {
        dir: input.trim().to_string(),
        ok: false,
        problem: None,
        warning: None,
        drive: String::new(),
        free_bytes: 0,
        need_bytes: ctx.need_bytes,
        running: false,
    };
    let dir = match paths::normalize_dir(input) {
        Ok(d) => d,
        Err(why) => {
            out.problem = Some(why);
            return out;
        }
    };
    out.dir = dir.clone();
    let letter = dir.chars().next().unwrap_or('C');
    out.drive = format!("{letter}:");
    let path = PathBuf::from(&dir);
    out.problem = problem(&path, &dir, letter, ctx, &mut out.free_bytes);
    out.ok = out.problem.is_none();
    if path.is_dir() {
        out.running = ctx.probe.running_from(&path, &ctx.exe_names);
        out.warning = warning(&path, ctx);
    }
    out
}

fn problem(path: &Path, dir: &str, letter: char, ctx: &CheckCtx, free_out: &mut u64) -> Option<String> {
    match ctx.probe.drive_kind(letter) {
        DriveKind::Missing => return Some(format!("Диска {letter}: нет на этом компьютере.")),
        DriveKind::Network => {
            return Some(format!("{letter}: — сетевой диск. Выберите папку на диске этого компьютера."));
        }
        DriveKind::Optical => return Some(format!("{letter}: — дисковод CD/DVD, туда установить нельзя.")),
        DriveKind::Unknown => return Some(format!("Диск {letter}: не распознан — выберите другой.")),
        DriveKind::Fixed | DriveKind::Removable | DriveKind::RamDisk => {}
    }
    if let Some(update) = ctx.update_dir
        && !paths::same_path(path, Path::new(update))
    {
        return Some(format!("DXMod уже установлен в «{update}» — обновление ставится туда же."));
    }
    let (windows, admin) = ctx.probe.system_dirs();
    if windows.iter().any(|w| is_same_or_inside(path, w)) {
        return Some("Это системная папка Windows — выберите другую.".into());
    }
    let first = dir.split('\\').nth(1).map(fold).unwrap_or_default();
    let on_system_drive = letter.eq_ignore_ascii_case(&ctx.probe.system_drive());
    if admin.iter().any(|a| is_same_or_inside(path, a)) || (on_system_drive && first.starts_with("program files")) {
        return Some(
            "Для папки «Program Files» на системном диске нужны права администратора, а установщик DXMod \
             работает без них — выберите другую папку."
                .into(),
        );
    }
    if let Some(existing) = path.ancestors().find(|p| p.exists())
        && !existing.is_dir()
    {
        return Some(format!("«{}» — это файл, а не папка. Выберите папку.", existing.display()));
    }
    if let Some(build) = inside_build(path) {
        return Some(format!(
            "Эта папка внутри сборки модов или папки игры («{}») — DXMod ставится отдельно от сборок.",
            build.display()
        ));
    }
    let clashing = clashes(path, &ctx.own_files, ctx.update_dir);
    if !clashing.is_empty() {
        return Some(clash_problem(&clashing));
    }
    let Some(existing) = nearest_existing(path) else {
        return Some(format!("Диска {letter}: нет на этом компьютере."));
    };
    if !can_write(&existing, existing == path) {
        return Some(format!("Нет права записи в «{}» — выберите другую папку.", existing.display()));
    }
    if let Some(free) = ctx.probe.free_bytes(&existing) {
        *free_out = free;
        if free < ctx.need_bytes {
            return Some(format!(
                "На диске {letter}: не хватает места: нужно {}, свободно {}.",
                human_size(ctx.need_bytes),
                human_size(free)
            ));
        }
    }
    None
}

fn warning(path: &Path, ctx: &CheckCtx) -> Option<String> {
    if let Ok(m) = manifest::read(path) {
        return Some(format!("Здесь уже стоит DXMod {} — он обновится, настройки останутся.", m.version));
    }
    if let Some(update) = ctx.update_dir
        && paths::same_path(path, Path::new(update))
    {
        let v = ctx.installed_version.filter(|v| !v.is_empty()).map(|v| format!(" {v}")).unwrap_or_default();
        return Some(format!("Здесь уже стоит DXMod{v} — он обновится, настройки останутся."));
    }
    if path.join(MAIN_EXE).is_file() {
        return Some("Здесь уже лежит DXMod — его файлы заменятся, настройки останутся.".into());
    }
    let not_empty = std::fs::read_dir(path).map(|mut rd| rd.next().is_some()).unwrap_or(false);
    // Only our own list there means a half-removed DXMod: nothing of anyone else's.
    let only_manifest = std::fs::read_dir(path)
        .map(|rd| rd.filter_map(Result::ok).all(|e| fold(&e.file_name().to_string_lossy()) == fold(MANIFEST)))
        .unwrap_or(false);
    (not_empty && !only_manifest).then(|| "Папка не пустая — DXMod положит свои файлы рядом.".into())
}
