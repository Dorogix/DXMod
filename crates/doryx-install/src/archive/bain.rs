//! BAIN packages (MO2 parity part 3 stage 2; MO2's `installer_bain`, rules in
//! `docs\notes\mo2-parity-part3-stage2.md`).
//!
//! - **Candidates** are the archive's top folders only, except `fomod`, `omod conversion data`,
//!   `images`, `screenshots`, `docs` and folders whose name starts with `--` (compared ignoring
//!   case): those are [`BainInfo::ignored`].
//! - **A package** is a candidate whose content looks like Data — the same check that finds the
//!   Data root of a plain archive (plugins / BSAs / `.ini` at its root, or `meshes`, `textures`,
//!   `scripts`, `interface`, `sound`, `SKSE`, `seq`… folders). The other candidates are
//!   [`BainInfo::unsure`] (MO2 asks «ставить как BAIN?»).
//! - **BAIN** = at least 2 packages, the archive is no FOMOD (`fomod\ModuleConfig.xml` wins) and
//!   its root itself is not recognised as Data (MO2's simple installer goes first). No number
//!   at the start of a name is needed.
//! - **Default choice**: packages whose name starts with `00`; the app replaces it with the
//!   packages chosen at the last install of the mod ([`super::layout::bain_choose`]).
//! - **Install** ([`plan`]): the chosen packages are merged into the mod root in name order
//!   (ignoring case): a later package overrides an earlier one (Wrye Bash). Inside a package the
//!   files are mapped as a plain Data root: files for the game folder go to `Root\` (Root
//!   Builder), FOMOD metadata is left out. Files at the top of the archive (`package.txt`…) are
//!   never installed.
//! - **`package.txt`** at the top (≤ [`README_MAX`]) is the package description: UTF-8 (BOM
//!   or not), UTF-16 with a BOM, else CP1251.

use serde::Serialize;

use super::layout::{Mapped, PREVIEW_MAX, Shape, Tree, map_files};
use crate::plan::{InstallPlan, PlannedFile};
use crate::source::SourceEntry;

/// Largest `package.txt` shown.
pub const README_MAX: u64 = 64 * 1024;
/// The description file at the top of a BAIN archive.
pub const README: &str = "package.txt";
/// Top folders that are never packages (MO2's `installer_bain`), besides those starting with `--`.
const IGNORED: &[&str] = &["fomod", "omod conversion data", "images", "screenshots", "docs"];

/// `BainPackage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BainPackage {
    /// The top folder, as spelled in the archive.
    pub name: String,
    pub files: usize,
    pub size_bytes: u64,
    /// Plugins at the package's root (archive spelling, sorted ignoring case).
    pub plugins: Vec<String>,
    /// The default: the name starts with `00`, or the package was chosen at the last install.
    pub checked: bool,
    /// Chosen at the last install of the mod this archive updates.
    pub previous: bool,
    /// The destination paths of this package alone inside the mod, spelled as
    /// `InstallAnalysis.preview` (`meshes/tower.nif`, `Root/skse64_loader.exe`), sorted ignoring
    /// case, at most [`PREVIEW_MAX`].
    pub preview: Vec<String>,
}

/// `BainInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BainInfo {
    /// Name order (ignoring case).
    pub packages: Vec<BainPackage>,
    /// Top folders that are never packages (`fomod`, `docs`, `images`, `screenshots`,
    /// `omod conversion data`, `--…`).
    pub ignored: Vec<String>,
    /// Top folders that do not look like Data.
    pub unsure: Vec<String>,
    /// `package.txt` (≤ [`README_MAX`]); `None` = none or not read.
    pub readme: Option<String>,
}

impl BainInfo {
    /// The names of the checked packages, in name order.
    pub fn checked(&self) -> Vec<String> {
        self.packages.iter().filter(|p| p.checked).map(|p| p.name.clone()).collect()
    }

    /// The package of `name` (ignoring case).
    pub fn package(&self, name: &str) -> Option<&BainPackage> {
        self.packages.iter().find(|p| p.name.to_lowercase() == name.to_lowercase())
    }
}

/// A top folder that is never a package.
pub fn is_ignored(name: &str) -> bool {
    let l = name.to_lowercase();
    IGNORED.contains(&l.as_str()) || l.starts_with("--")
}

/// The default choice of a package: its name starts with `00`.
pub fn default_checked(name: &str) -> bool {
    name.starts_with("00")
}

fn is_plugin(name: &str) -> bool {
    let l = name.to_lowercase();
    l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
}

/// The BAIN packages of an archive (`entries` without junk, `tree` of them), or `None` when it is
/// not BAIN (fewer than 2 packages). The caller decides that the archive is no FOMOD and that its
/// root is not Data; `readme` is filled by the caller.
pub(crate) fn detect(tree: &Tree, entries: &[&SourceEntry]) -> Option<BainInfo> {
    let mut packages = Vec::new();
    let mut ignored = Vec::new();
    let mut unsure = Vec::new();
    for (key, name) in tree.child_dirs("") {
        if is_ignored(name) {
            ignored.push(name.to_string());
            continue;
        }
        if !tree.data_like(key) {
            unsure.push(name.to_string());
            continue;
        }
        let prefix = format!("{key}/");
        let own: Vec<&SourceEntry> =
            entries.iter().copied().filter(|e| e.path.to_lowercase().starts_with(&prefix)).collect();
        let mut plugins: Vec<String> = tree.child_files(key).iter().filter(|f| is_plugin(f)).map(|f| f.to_string()).collect();
        plugins.sort_by_key(|p| p.to_lowercase());
        plugins.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        // The same mapping as `plan` for this package alone.
        let Mapped { plan: own_plan, .. } = map_files(&own, &Shape::DataRoot { base: name.to_string() });
        let mut preview: Vec<String> = own_plan.resolved().iter().map(|f| f.dest.clone()).collect();
        preview.sort_by_key(|p| p.to_lowercase());
        preview.truncate(PREVIEW_MAX);
        packages.push(BainPackage {
            name: name.to_string(),
            files: own.len(),
            size_bytes: own.iter().map(|e| e.size).sum(),
            plugins,
            checked: default_checked(name),
            previous: false,
            preview,
        });
    }
    // `child_dirs` is sorted by the folded name already: name order.
    (packages.len() >= 2).then_some(BainInfo { packages, ignored, unsure, readme: None })
}

/// The plan of the packages `chosen` (top folder names, any case; unknown names are ignored):
/// each package mapped as a Data root, merged in name order — a later package has a higher
/// priority and overrides an earlier one. Files outside the chosen packages are not planned.
pub(crate) fn plan(entries: &[&SourceEntry], chosen: &[String]) -> InstallPlan {
    let mut keys: Vec<String> = chosen.iter().map(|c| c.to_lowercase()).collect();
    keys.sort();
    keys.dedup();
    let mut files: Vec<PlannedFile> = Vec::new();
    for (priority, key) in keys.iter().enumerate() {
        let prefix = format!("{key}/");
        let own: Vec<&SourceEntry> = entries
            .iter()
            .copied()
            .filter(|e| e.path.to_lowercase().starts_with(&prefix))
            .collect();
        let Some(first) = own.first() else { continue };
        let base = first.path.split('/').next().unwrap_or_default().to_string();
        let Mapped { plan, .. } = map_files(&own, &Shape::DataRoot { base });
        files.extend(plan.files.into_iter().map(|f| PlannedFile { priority: priority as i32, ..f }));
    }
    InstallPlan { files }
}

/// The text of `package.txt`: UTF-8 (BOM or not), UTF-16 with a BOM, else CP1251; CRLF as LF,
/// trailing whitespace cut. `None` when nothing is left.
pub fn readme_text(bytes: &[u8]) -> Option<String> {
    let text = if let Some(body) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else if let Some(body) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else {
        let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        match std::str::from_utf8(body) {
            Ok(s) => s.to_string(),
            Err(_) => encoding_rs::WINDOWS_1251.decode_without_bom_handling(body).0.into_owned(),
        }
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim_end();
    (!text.trim().is_empty()).then(|| text.to_string())
}
