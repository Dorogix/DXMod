//! «Рецепты», stage B: the choices of every FOMOD install DXMod finishes, kept in
//! `<instance>\dxmod\fomod-choices.json` by mod folder (case-insensitive) — the installer, the
//! starter pack's automatic FOMOD, the «Русификатор» translations (all through `installMod`) and a
//! «Примерочная» keep. `meta.ini` is never written for this (MO2 keeps no such field). A recipe
//! carries a linked mod's recorded choices; the player's DXMod repeats them (stage D).
//!
//! The file is replaced crash-safely (temp file, write-through rename); writers of this process
//! take one lock, so two installs never lose each other's record.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use doryx_core::text::eq_fold;
use serde::{Deserialize, Serialize};

use crate::state::lock;

/// The file inside `<instance>\dxmod`.
pub const FILE: &str = "fomod-choices.json";
/// A file that could not be read is kept under this name when a new record replaces it.
pub const DAMAGED: &str = "fomod-choices.damaged.json";
pub const FORMAT: &str = "dxmod-fomod-choices";

/// One line of a wizard's recap: a group of a visited step and the options picked there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FomodStepChoice {
    pub step: String,
    pub group: String,
    pub options: Vec<String>,
}

impl From<&doryx_install::fomod::Choice> for FomodStepChoice {
    fn from(c: &doryx_install::fomod::Choice) -> Self {
        FomodStepChoice {
            step: c.step.clone(),
            group: c.group.clone(),
            options: c.options.clone(),
        }
    }
}

/// The steps of a finished wizard.
pub fn steps_of(choices: &[doryx_install::fomod::Choice]) -> Vec<FomodStepChoice> {
    choices.iter().map(FomodStepChoice::from).collect()
}

/// The record of one mod folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FomodRecord {
    /// The archive's file name.
    pub archive: String,
    /// ISO, local time.
    pub at: String,
    pub steps: Vec<FomodStepChoice>,
}

impl FomodRecord {
    /// The record is of an install of `archive` (a file name or a path; case-insensitive).
    pub fn is_of(&self, archive: &str) -> bool {
        eq_fold(&self.archive, file_name(archive))
    }
}

/// The file name of an archive path.
fn file_name(archive: &str) -> &str {
    archive.rsplit(['\\', '/']).next().unwrap_or(archive)
}

/// `fomod-choices.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FomodChoicesFile {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u32,
    /// Mod folder (as spelled when recorded) → its record.
    #[serde(default)]
    pub mods: BTreeMap<String, FomodRecord>,
}

impl FomodChoicesFile {
    /// The record of `mod_name` (case-insensitive).
    pub fn get(&self, mod_name: &str) -> Option<&FomodRecord> {
        self.mods
            .iter()
            .find(|(k, _)| eq_fold(k, mod_name))
            .map(|(_, r)| r)
    }
}

/// Writers of this process.
static WRITE: Mutex<()> = Mutex::new(());

pub fn path(dxmod: &Path) -> PathBuf {
    dxmod.join(FILE)
}

/// The file's records; a missing or unreadable file has none.
pub fn load(dxmod: &Path) -> FomodChoicesFile {
    std::fs::read(path(dxmod))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// Reads the file for a change; one that cannot be parsed counts as empty once it is kept aside as
/// [`DAMAGED`] (when that fails, so does the change: the damaged records are never lost).
fn load_for_write(dxmod: &Path) -> io::Result<FomodChoicesFile> {
    let p = path(dxmod);
    match std::fs::read(&p) {
        Ok(d) => match serde_json::from_slice(&d) {
            Ok(f) => Ok(f),
            Err(_) => {
                std::fs::copy(&p, dxmod.join(DAMAGED))?;
                Ok(FomodChoicesFile::default())
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(FomodChoicesFile::default()),
        Err(e) => Err(e),
    }
}

fn save(dxmod: &Path, mut file: FomodChoicesFile) -> io::Result<()> {
    file.format = FORMAT.into();
    file.version = 1;
    std::fs::create_dir_all(dxmod)?;
    let data = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    crate::timeline::store::write_durable(&path(dxmod), &data)
}

/// Records the choices of a FOMOD install into `mod_name` (another spelling of the same folder
/// is replaced). `archive` is the archive's file name or path (only the name is kept).
pub fn record(
    dxmod: &Path,
    mod_name: &str,
    archive: &str,
    steps: Vec<FomodStepChoice>,
) -> io::Result<()> {
    let _g = lock(&WRITE);
    let mut file = load_for_write(dxmod)?;
    file.mods.retain(|k, _| !eq_fold(k, mod_name));
    let archive = file_name(archive).to_string();
    let at = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    file.mods.insert(
        mod_name.to_string(),
        FomodRecord {
            archive,
            at,
            steps,
        },
    );
    save(dxmod, file)
}

/// The lines of `old` with those of `new` added (an install merged into the folder): a step and
/// group `old` has (case-insensitive) gets the options it lacks, after its own; another line goes
/// right after the last line of `new` met so far in `old`, so a wizard's order stays.
pub fn merge_steps(old: &[FomodStepChoice], new: &[FomodStepChoice]) -> Vec<FomodStepChoice> {
    let mut out = old.to_vec();
    let mut at = 0usize;
    for n in new {
        match out
            .iter()
            .position(|o| eq_fold(&o.step, &n.step) && eq_fold(&o.group, &n.group))
        {
            Some(k) => {
                for opt in &n.options {
                    if !out[k].options.iter().any(|x| eq_fold(x, opt)) {
                        out[k].options.push(opt.clone());
                    }
                }
                at = at.max(k + 1);
            }
            None => {
                out.insert(at, n.clone());
                at += 1;
            }
        }
    }
    out
}

/// Records the choices of a FOMOD install MERGED into the existing folder `mod_name`
/// («Объединить»): the earlier files stay, so do their choices. No record yet: `steps` are
/// recorded. A record of the same archive gets them added ([`merge_steps`]). A record of another
/// archive is kept as it is (`Ok(false)`, nothing written): the choices of two installers make no
/// path of one wizard.
pub fn record_merge(
    dxmod: &Path,
    mod_name: &str,
    archive: &str,
    steps: Vec<FomodStepChoice>,
) -> io::Result<bool> {
    let _g = lock(&WRITE);
    let mut file = load_for_write(dxmod)?;
    let steps = match file.get(mod_name) {
        None => steps,
        Some(old) if old.is_of(archive) => merge_steps(&old.steps, &steps),
        Some(_) => return Ok(false),
    };
    file.mods.retain(|k, _| !eq_fold(k, mod_name));
    let at = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    file.mods.insert(
        mod_name.to_string(),
        FomodRecord {
            archive: file_name(archive).to_string(),
            at,
            steps,
        },
    );
    save(dxmod, file).map(|()| true)
}

/// The record of `from` follows its folder renamed to `to` (`renameMod`). `Ok(false)`: there was
/// none (nothing written).
pub fn rename(dxmod: &Path, from: &str, to: &str) -> io::Result<bool> {
    let _g = lock(&WRITE);
    if !path(dxmod).is_file() {
        return Ok(false);
    }
    let mut file = load_for_write(dxmod)?;
    let Some(key) = file.mods.keys().find(|k| eq_fold(k, from)).cloned() else {
        return Ok(false);
    };
    let Some(rec) = file.mods.remove(&key) else {
        return Ok(false);
    };
    file.mods.retain(|k, _| !eq_fold(k, to));
    file.mods.insert(to.to_string(), rec);
    save(dxmod, file).map(|()| true)
}

/// Forgets the record of `mod_name` (a plain archive replaced the FOMOD install). `Ok(false)`:
/// there was none (nothing written).
pub fn forget(dxmod: &Path, mod_name: &str) -> io::Result<bool> {
    let _g = lock(&WRITE);
    if !path(dxmod).is_file() {
        return Ok(false);
    }
    let mut file = load_for_write(dxmod)?;
    let before = file.mods.len();
    file.mods.retain(|k, _| !eq_fold(k, mod_name));
    if file.mods.len() == before {
        return Ok(false);
    }
    save(dxmod, file).map(|()| true)
}
