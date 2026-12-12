//! MO2 parity part 3 stage 2: the BAIN packages chosen at every BAIN install DXMod finishes, kept
//! in `<instance>\dxmod\bain-choices.json` next to the FOMOD choices
//! ([`crate::recipes::fomod_choices`]), by mod folder (case-insensitive). The next analysis of an
//! archive that updates that mod ticks the same packages (`BainPackage.previous` / `checked`, MO2
//! keeps them as `option0`, `option1`… of the mod). `meta.ini` is never written for this.
//!
//! An install of another kind into the folder (a plain archive or a FOMOD, except a merge) forgets
//! the record; a BAIN merge into the folder adds its packages to it; `renameMod` carries it to the
//! new name. The file is replaced crash-safely (temp file,
//! write-through rename); writers of this process take one lock.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use doryx_core::text::eq_fold;
use doryx_install::archive::{self as arc, Analysis, BainInfo};
use doryx_install::source::ModSource;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::recovery::instance_data_dir;
use crate::state::{Core, lock};

/// Refusal of an install of a BAIN archive without a package.
pub const NONE_CHOSEN: &str = "Выберите хотя бы одну часть пакета BAIN.";
/// Refusal of an install without a choice (starter pack, «Русификатор», «Рецепты») when the
/// archive has no default package.
pub const NO_DEFAULT: &str = "В пакете BAIN нет частей по умолчанию (00…) — установите архив обычной установкой и выберите части.";
/// Refusal of «Примерочная» for a BAIN archive (contract: `TryOnSource`).
pub const TRYON: &str = "Пакет BAIN пока нельзя примерить — установите его обычным способом.";

/// The packages of `info` that `wanted` names (any case), in name order and as the archive spells
/// them. Refused (Russian): nothing chosen, a name the analysis does not have.
pub fn chosen(info: &BainInfo, wanted: Option<&[String]>) -> AppResult<Vec<String>> {
    let wanted = wanted.unwrap_or_default();
    if wanted.iter().all(|w| w.trim().is_empty()) {
        return Err(AppError::new(NONE_CHOSEN));
    }
    let mut out: Vec<String> = Vec::new();
    for w in wanted.iter().filter(|w| !w.trim().is_empty()) {
        let p = info.package(w).ok_or_else(|| {
            AppError::new(format!(
                "В пакете BAIN нет части «{w}» — откройте установку этого архива заново."
            ))
        })?;
        if !out.iter().any(|o| eq_fold(o, &p.name)) {
            out.push(p.name.clone());
        }
    }
    // Name order as the analysis lists them.
    out.sort_by_key(|n| info.packages.iter().position(|p| eq_fold(&p.name, n)));
    Ok(out)
}

impl Core {
    /// A BAIN analysis of an archive that updates `mod_name`: the packages of that mod's last BAIN
    /// install become `previous` and the default choice ([`arc::bain_choose`]); nothing recorded:
    /// the default stays.
    pub(crate) fn bain_last_choice(&self, src: &dyn ModSource, analysis: &mut Analysis, mod_name: &str) {
        let Ok(dxmod) = self.with_session(|s| Ok(instance_data_dir(&s.instance))) else {
            return;
        };
        if let Some(previous) = packages_of(&dxmod, mod_name) {
            arc::bain_choose(src, analysis, &previous);
        }
    }

    /// `getBainChoice`: the packages of the last BAIN install of the mod folder `name` (any case;
    /// `None`: none recorded). The installer ticks them when the owner picks another mod to replace
    /// or merge into than the one the analysis found. Read-only.
    pub fn get_bain_choice(&self, name: &str) -> AppResult<Option<Vec<String>>> {
        self.wait_ready();
        let dxmod = self.with_session(|s| Ok(instance_data_dir(&s.instance)))?;
        let name = name.trim();
        Ok(if name.is_empty() { None } else { packages_of(&dxmod, name) })
    }

    /// The packages a BAIN archive installs when nobody chose them (starter pack, «Русификатор»,
    /// «Рецепты», «Что изменится» without packages): those of the last BAIN install of `mod_name`,
    /// else those starting with «00»; none: refused ([`NO_DEFAULT`]).
    pub(crate) fn bain_defaults(&self, src: &dyn ModSource, analysis: &mut Analysis, mod_name: &str) -> AppResult<Vec<String>> {
        self.bain_last_choice(src, analysis, mod_name);
        let chosen = analysis.bain.as_ref().map(BainInfo::checked).unwrap_or_default();
        if chosen.is_empty() {
            return Err(AppError::new(NO_DEFAULT));
        }
        Ok(chosen)
    }
}

/// The file inside `<instance>\dxmod`.
pub const FILE: &str = "bain-choices.json";
/// A file that could not be read is kept under this name when a new record replaces it.
pub const DAMAGED: &str = "bain-choices.damaged.json";
pub const FORMAT: &str = "dxmod-bain-choices";

/// The record of one mod folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BainRecord {
    /// The archive's file name.
    pub archive: String,
    /// ISO, local time.
    pub at: String,
    /// The chosen packages (top folder names), in name order.
    pub packages: Vec<String>,
}

/// `bain-choices.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BainChoicesFile {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u32,
    /// Mod folder (as spelled when recorded) → its record.
    #[serde(default)]
    pub mods: BTreeMap<String, BainRecord>,
}

impl BainChoicesFile {
    /// The record of `mod_name` (case-insensitive).
    pub fn get(&self, mod_name: &str) -> Option<&BainRecord> {
        self.mods.iter().find(|(k, _)| eq_fold(k, mod_name)).map(|(_, r)| r)
    }
}

/// Writers of this process.
static WRITE: Mutex<()> = Mutex::new(());

pub fn path(dxmod: &Path) -> PathBuf {
    dxmod.join(FILE)
}

/// The file's records; a missing or unreadable file has none.
pub fn load(dxmod: &Path) -> BainChoicesFile {
    std::fs::read(path(dxmod))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// The packages chosen at the last BAIN install of `mod_name` (none recorded: `None`).
pub fn packages_of(dxmod: &Path, mod_name: &str) -> Option<Vec<String>> {
    load(dxmod).get(mod_name).map(|r| r.packages.clone())
}

/// Reads the file for a change; one that cannot be parsed counts as empty once it is kept aside as
/// [`DAMAGED`] (when that fails, so does the change).
fn load_for_write(dxmod: &Path) -> io::Result<BainChoicesFile> {
    let p = path(dxmod);
    match std::fs::read(&p) {
        Ok(d) => match serde_json::from_slice(&d) {
            Ok(f) => Ok(f),
            Err(_) => {
                std::fs::copy(&p, dxmod.join(DAMAGED))?;
                Ok(BainChoicesFile::default())
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BainChoicesFile::default()),
        Err(e) => Err(e),
    }
}

fn save(dxmod: &Path, mut file: BainChoicesFile) -> io::Result<()> {
    file.format = FORMAT.into();
    file.version = 1;
    std::fs::create_dir_all(dxmod)?;
    let data = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    crate::timeline::store::write_durable(&path(dxmod), &data)
}

/// Records the packages of a BAIN install into `mod_name` (another spelling of the same folder is
/// replaced). `archive` is the archive's file name or path (only the name is kept).
pub fn record(dxmod: &Path, mod_name: &str, archive: &str, packages: Vec<String>) -> io::Result<()> {
    let _g = lock(&WRITE);
    let mut file = load_for_write(dxmod)?;
    file.mods.retain(|k, _| !eq_fold(k, mod_name));
    let archive = archive.rsplit(['\\', '/']).next().unwrap_or(archive).to_string();
    let at = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    file.mods.insert(mod_name.to_string(), BainRecord { archive, at, packages });
    save(dxmod, file)
}

/// Records the packages of a BAIN install MERGED into the existing folder `mod_name`
/// («Объединить»): the earlier packages' files stay, so the record keeps them — the union of both
/// lists (any case once, the earlier spelling), in name order. `archive` becomes the record's.
pub fn record_merge(dxmod: &Path, mod_name: &str, archive: &str, packages: Vec<String>) -> io::Result<()> {
    let _g = lock(&WRITE);
    let mut file = load_for_write(dxmod)?;
    let mut all = file.get(mod_name).map(|r| r.packages.clone()).unwrap_or_default();
    for p in packages {
        if !all.iter().any(|o| eq_fold(o, &p)) {
            all.push(p);
        }
    }
    all.sort_by_key(|n| n.to_lowercase());
    file.mods.retain(|k, _| !eq_fold(k, mod_name));
    let archive = archive.rsplit(['\\', '/']).next().unwrap_or(archive).to_string();
    let at = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    file.mods.insert(mod_name.to_string(), BainRecord { archive, at, packages: all });
    save(dxmod, file)
}

/// The record of `from` follows its folder renamed to `to`. `Ok(false)`: there was none.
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

/// Forgets the record of `mod_name` (another kind of install replaced the BAIN one). `Ok(false)`:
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
