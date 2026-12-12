//! «Русификатор-радар», stage C (design note §3.5–3.7, decisions §8): «Поставить перевод».
//!
//! - `planTranslationInstall(archive, forModId)` — read-only. The archive (7z / zip / rar; an
//!   unpacked folder too) is mapped to Data paths the way the installer maps it (one wrapper
//!   folder stripped, `doryx_install::archive::simple_plan`); the plugins, `strings` tables and
//!   `_RUSSIAN.txt` menus are extracted into a temporary folder of DXMod's data (removed again),
//!   never into the build. Each plugin is compared with the owner's copy and the current winner
//!   (`doryx_insight::ru_radar::compare`), tables and menus with the build's plugin and English
//!   file; the verdicts and texts are `doryx_insight::ru_radar::install::plan`.
//!   - «Уже стоит» (C+): every planned file is compared byte for byte with the loose copy the
//!     game loads now at that Data path (a copy inside a BSA never counts; readmes and the
//!     installer's own files are left out; other files of an archive are read only when every
//!     size matches). All the same → `alreadyInBuild`, blocked; some → `identical` and a warning.
//!   - FOMOD (C+): without `fomodSession` the plan has only `fomod: true` (the UI runs the
//!     installer's wizard); with a finished session of this archive the files that session would
//!     install are planned ([`Core::fomod_snapshot`]: the session stays for `installMod`, which
//!     uses it up; sessions live as the installer keeps them — at most four, a profile switch
//!     makes them stale).
//! - `installTranslation(req)` — the click is the consent. It plans again and refuses when the
//!   plan is blocked, when `needsConsent` is not accepted, while MO2 / the game / a tool runs, or
//!   when the original is not in the profile; a FOMOD translation needs its finished session
//!   (`req.fomodSession`, of the same archive). The mod is installed by `installMod` (mode "new", or
//!   "replace" when a mod of that name exists: the old folder goes to `dxmod\replaced`; enabled; no
//!   section), its plugins' light flag is set on the installed copy when the plan says `eslFix`,
//!   then it is moved right after the original (higher priority, «ниже» in the list) — or right
//!   after a plain duplicate with `placeAboveCopies` — with user sort rules «перевод ниже
//!   оригинала» (and «ниже копии») that keep it there. The profile lists are backed up by the
//!   install, one «Машина времени» event «Перевод: <мод>» covers it all, the radar rescans.
//! - `removeTranslation(modName)` — translations DXMod installed only: the mod leaves the list,
//!   its folder moves to `<instance>\dxmod\replaced\<mod> <time>` (never deleted; disabled in place
//!   when it cannot move), its sort rules go, one event, a rescan.
//!
//! The installs are remembered in `<dxmod-data>\ru-radar\translations.json` («instance|profile» →
//! entries by mod name); every report carries them as `translations` ([`Core::ru_fill_translations`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ModEntry, ModKind, OriginKind};
use doryx_insight::ru_radar::compare::{self, PluginShape};
use doryx_insight::ru_radar::install::{
    self as ri, CopyIn, HiderIn, PlanIn, PluginCheckIn, StringsIn,
};
use doryx_insight::ru_radar::strings::{self, LocalTables};
use doryx_insight::ru_radar::text::TableKind;
use doryx_insight::ru_radar::walk::{PluginText, WalkOptions, walk_file};
use doryx_insight::ru_radar::{
    self as rr, RuInstallPlan, RuInstallRequest, RuRadarReport, mcm, names,
};
use doryx_install::archive::{
    self as arc, AnalyzeOptions, ArchiveSource, DownloadMeta, ExistingMod, NexusInfo,
};
use doryx_install::source::{DirSource, ModSource, SourceEntry, norm};
use serde::{Deserialize, Serialize};

use super::collect::{self, ArchiveFiles, ScanJob};
use super::hidden_key;
use crate::api::{NewSortRule, TaskOutcome, TimelineEventKind};
use crate::error::{AppError, AppResult};
use crate::install::{
    FomodSnapshot, FomodSnapshotSource, InstallModeArg, InstallRequest, InstallResult,
};
use crate::state::{Core, lock};
use crate::vdata::archives::DirCache;

/// Task id of a plan / an install / a removal.
pub const TASK_TRANSLATION: &str = "ru-translation";
/// The note of the sort rules DXMod adds.
pub const RULE_NOTE: &str = "Русификатор: перевод сразу после оригинала";
/// A translation DXMod did not install.
pub const NOT_OURS: &str = "Этот перевод ставил не DXMod — уберите его в списке модов";

// ------------------------------------------------------------------------------ translations.json

/// One remembered install (`<dxmod-data>\ru-radar\translations.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationRecord {
    pub mod_name: String,
    pub for_mod: String,
    #[serde(default)]
    pub nexus_mod_id: Option<i64>,
    #[serde(default)]
    pub file_id: Option<i64>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub original_version: Option<String>,
    pub installed_at: String,
    /// Ids of the sort rules DXMod added for it.
    #[serde(default)]
    pub rules: Vec<String>,
    /// Plugins whose installed copy got the light flag.
    #[serde(default)]
    pub esl_fix: Vec<String>,
}

/// «instance|profile» (folded) → the profile's translations.
pub type TranslationsAll = BTreeMap<String, Vec<TranslationRecord>>;

fn translations_file(data_dir: &Path) -> PathBuf {
    data_dir.join("ru-radar").join("translations.json")
}

/// Every remembered install (an unreadable file reads as none).
pub fn read_translations_all(data_dir: &Path) -> TranslationsAll {
    std::fs::read(translations_file(data_dir))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn write_translations_all(data_dir: &Path, all: &TranslationsAll) -> AppResult<()> {
    let file = translations_file(data_dir);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| AppError::new(format!("Не удалось сохранить список переводов: {e}")))?;
    }
    let data = serde_json::to_vec_pretty(all).unwrap_or_default();
    doryx_core::fsutil::atomic_write(&file, &data)
        .map_err(|e| AppError::new(format!("Не удалось сохранить список переводов: {e}")))
}

// ------------------------------------------------------------------------------ the plan

/// What a plan reads of the build: taken from the session, or read-only (the real-build test).
pub struct PlanBuild<'a> {
    pub job: &'a ScanJob,
    pub mods: &'a [ModEntry],
    pub mods_dir: &'a Path,
    pub existing: &'a [ExistingMod],
    pub bsa_cache: &'a DirCache,
    /// Mods known as translations of the original: DXMod's own installs for it
    /// (`translations.json`) and the original row's `translatedBy`. A mod of the chosen name
    /// among them may be replaced; any other mod of that name blocks the plan.
    pub ours: &'a [String],
    /// MO2 parity part 3 stage 2: `<instance>\dxmod` — a BAIN translation is planned with the
    /// packages its install takes (the last choice of that mod, recorded there); None = only «00».
    pub dxmod_dir: Option<&'a Path>,
}

/// What `installTranslation` needs beyond the plan.
#[derive(Debug, Clone, Default)]
pub struct PlanFacts {
    /// The plain copy «выше копии» goes above, and why it cannot.
    pub above_copy: Option<String>,
    pub above_refused: Option<String>,
    pub esl_fix: Vec<String>,
    /// Nexus facts of the archive (`.meta`, its name).
    pub nexus: Option<NexusInfo>,
    /// With «выше копии» only: plugins that get the light flag, and the consent lines.
    pub esl_fix_above: Vec<String>,
    pub above_consent: Vec<String>,
}

/// One planned file: where it goes (`/`, folded for the checks) and where to read it.
struct Planned {
    dest: String,
    folded: String,
    local: PathBuf,
    /// Unpacked size in the archive.
    size: u64,
}

/// The two files have the same bytes.
fn same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    if !ma.is_file() || !mb.is_file() || ma.len() != mb.len() {
        return false;
    }
    let (Ok(fa), Ok(fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (mut ra, mut rb) = (std::io::BufReader::new(fa), std::io::BufReader::new(fb));
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    let mut left = ma.len();
    while left > 0 {
        let n = left.min(ba.len() as u64) as usize;
        if ra.read_exact(&mut ba[..n]).is_err() || rb.read_exact(&mut bb[..n]).is_err() {
            return false;
        }
        if ba[..n] != bb[..n] {
            return false;
        }
        left -= n as u64;
    }
    true
}

/// Readmes and pictures at the mod root: installed, never «другие файлы».
fn root_doc(folded: &str) -> bool {
    !folded.contains('/')
        && (folded == "meta.ini"
            || folded.rsplit_once('.').is_some_and(|(_, e)| {
                matches!(
                    e,
                    "txt"
                        | "md"
                        | "pdf"
                        | "htm"
                        | "html"
                        | "rtf"
                        | "url"
                        | "doc"
                        | "docx"
                        | "odt"
                        | "nfo"
                        | "png"
                        | "jpg"
                        | "jpeg"
                        | "gif"
                        | "bmp"
                        | "webp"
                        | "lnk"
                )
            }))
}

fn is_plugin(folded: &str) -> bool {
    !folded.contains('/')
        && (folded.ends_with(".esp") || folded.ends_with(".esm") || folded.ends_with(".esl"))
}

/// `strings/<stem>_russian.<ext>` → (stem as written, table kind).
fn strings_file(dest: &str) -> Option<(String, TableKind)> {
    let (dir, name) = dest.rsplit_once('/')?;
    if !dir.eq_ignore_ascii_case("strings") {
        return None;
    }
    let (stem, ext) = name.rsplit_once('.')?;
    let kind = TableKind::ALL
        .into_iter()
        .find(|k| k.ext().eq_ignore_ascii_case(ext))?;
    let base = stem
        .len()
        .checked_sub("_russian".len())
        .filter(|&n| stem[n..].eq_ignore_ascii_case("_russian"))
        .map(|n| &stem[..n])?;
    (!base.is_empty()).then(|| (base.to_string(), kind))
}

/// `interface/translations/<base>_<lang>.txt` → (folded base, language, file name).
fn menu_dest(dest: &str) -> Option<(String, String, String)> {
    let (dir, name) = dest.rsplit_once('/')?;
    if !dir.eq_ignore_ascii_case("interface/translations") {
        return None;
    }
    let (base, lang) = mcm::menu_file(name)?;
    Some((base, lang, name.to_string()))
}

/// Scripts, MCM Helper configs and SKSE files: «не проверяются».
fn script_or_setting(folded: &str) -> bool {
    folded.starts_with("skse/")
        || folded.starts_with("mcm/config/")
        || folded.rsplit_once('.').is_some_and(|(_, e)| {
            matches!(e, "pex" | "psc" | "dll" | "json" | "ini" | "toml" | "yaml")
        })
}

/// A plugin file in a folder's root, any case.
fn find_root_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name) && e.path().is_file())
        .map(|e| e.path())
}

fn shape_of(path: &Path) -> PluginShape {
    compare::shape_file(path).unwrap_or_default()
}

/// A provider of a plugin in the build: (origin, label, priority for «above the original», path).
struct Provider {
    label: String,
    kind: OriginKind,
    /// The mod's priority; the game's Data lowest, Overwrite highest.
    rank: i64,
    path: PathBuf,
}

fn providers(job: &ScanJob, plugin: &str, skip: &HashSet<String>) -> Vec<Provider> {
    let index = &job.index;
    let Some(f) = index.find_file(plugin) else {
        return Vec::new();
    };
    let rel = index.file_rel_path(f);
    index
        .file_providers(f)
        .iter()
        .filter_map(|&o| {
            let og = index.origins().get(o as usize)?;
            if og.kind == OriginKind::Mod && skip.contains(fold_case(&og.name).as_ref()) {
                return None;
            }
            let rank = match og.kind {
                OriginKind::GameData => -1,
                OriginKind::Overwrite => i64::MAX,
                OriginKind::Mod => i64::from(og.mod_priority.unwrap_or(0)),
            };
            Some(Provider {
                label: collect::origin_label(og),
                kind: og.kind,
                rank,
                path: og.path.join(&rel),
            })
        })
        .collect()
}

/// Plans a translation install against the build (read-only; `staging`: an empty temporary
/// folder for an archive's files, removed by the caller).
pub(crate) fn plan_translation(
    build: &PlanBuild<'_>,
    archive: &Path,
    for_mod_id: u32,
    original: &str,
    staging: &Path,
    name_override: Option<&str>,
    fomod: Option<(&str, &FomodSnapshot)>,
) -> AppResult<(RuInstallPlan, PlanFacts)> {
    let orig = build
        .mods
        .iter()
        .find(|m| eq_fold(&m.name, original) && m.kind == ModKind::Regular && !m.is_separator)
        .ok_or_else(|| {
            AppError::new(format!(
                "Оригинала «{original}» нет в профиле — откройте радар заново."
            ))
        })?;
    let orig_dir = orig
        .path
        .clone()
        .unwrap_or_else(|| build.mods_dir.join(&orig.name));
    let orig_rank = i64::from(orig.priority);

    // The source and its Data paths.
    let is_dir = archive.is_dir();
    let dir_src: Option<DirSource> = if is_dir {
        Some(DirSource::open(archive).map_err(AppError::new)?)
    } else {
        None
    };
    let arc_src: Option<ArchiveSource> = if is_dir {
        None
    } else {
        if !archive.is_file() {
            return Err(AppError::new(format!(
                "Архив не найден: {}",
                archive.display()
            )));
        }
        Some(ArchiveSource::open(archive).map_err(AppError::new)?)
    };
    let src: &dyn ModSource = match (&dir_src, &arc_src) {
        (Some(d), _) => d,
        (_, Some(a)) => a,
        _ => {
            return Err(AppError::new(format!(
                "Архив не найден: {}",
                archive.display()
            )));
        }
    };
    let download = if is_dir {
        None
    } else {
        DownloadMeta::read_for(archive)
    };
    let cheap = arc_src.as_ref().is_none_or(ArchiveSource::random_access);
    let mut analysis = arc::analyze(
        src,
        archive,
        download.as_ref(),
        build.existing,
        AnalyzeOptions { cheap_reads: cheap },
    );
    let file_name = archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cleaned = if is_dir {
        arc::layout::fix_directory_name(&file_name).unwrap_or_default()
    } else {
        arc::layout::suggest_name(&file_name, download.as_ref())
    };
    // A mod (listed or only a folder) of a name, as written.
    let existing_of = |name: &str| {
        build
            .mods
            .iter()
            .find(|m| eq_fold(&m.name, name))
            .map(|m| m.name.clone())
            .or_else(|| {
                find_dir_ci(build.mods_dir, name)
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            })
    };
    let ours = |name: &str| build.ours.iter().any(|o| eq_fold(o, name));
    // The owner's name as typed; else the suggestion, made free of other mods' names.
    let name = match name_override.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => {
            let base = ri::translation_name(&orig.name, &cleaned);
            let mut n = base.clone();
            let mut k = 2;
            while k < 100 && existing_of(&n).is_some_and(|e| !ours(&e)) {
                n = format!("{base} ({k})");
                k += 1;
            }
            n
        }
    };
    // The install's own name is «self» too (it is replaced).
    let existing = existing_of(&name);
    let facts_nexus = analysis.nexus.clone();
    let mut input = PlanIn {
        archive: archive.display().to_string(),
        for_mod_id,
        original: orig.name.clone(),
        original_enabled: orig.enabled,
        name: name.clone(),
        existing_ours: existing.as_deref().is_some_and(ours),
        name_is_original: eq_fold(&name, &orig.name),
        existing: existing.clone(),
        fomod: arc::layout::fomod_root(src.files()).is_some(),
        slots_full: build.job.slots_full(),
        ..PlanIn::default()
    };
    // The files: the archive's own layout, or what a finished FOMOD session installs.
    let snapshot = match fomod {
        Some((sid, snap)) => {
            if !crate::install::same_dir(&snap.archive, archive) {
                return Err(AppError::new(
                    "Установщик FOMOD открыт для другого архива — пройдите его заново для этого перевода.",
                ));
            }
            input.fomod = true;
            input.fomod_session = Some(sid.to_string());
            Some(snap)
        }
        None => None,
    };
    if input.fomod && snapshot.is_none() {
        // The UI runs the FOMOD wizard first and plans again with its finished session.
        let out = ri::plan(input);
        return Ok((
            out.plan,
            PlanFacts {
                nexus: facts_nexus,
                ..PlanFacts::default()
            },
        ));
    }
    // MO2 parity part 3 stage 2: a BAIN translation is planned as `installMod` without a choice
    // installs it — the last choice of this mod, else «00»; none of them: the install's refusal.
    if snapshot.is_none() && analysis.layout == arc::Layout::Bain {
        if let Some(previous) = build.dxmod_dir.and_then(|d| crate::install::bain::packages_of(d, &name)) {
            arc::bain_choose(src, &mut analysis, &previous);
        }
        if analysis.bain.as_ref().is_none_or(|b| b.checked().is_empty()) {
            return Err(AppError::new(crate::install::bain::NO_DEFAULT));
        }
    }
    let plan = match snapshot {
        Some(snap) => snap.plan.clone(),
        None => arc::simple_plan(src, &analysis),
    };
    let resolved = plan.resolved();
    input.files = resolved.len();
    let src_dir = staging.join("src");
    // Where the files are read: extracted from an archive into `src_dir`, or in a folder.
    let (extract_from, root, listed): (Option<&ArchiveSource>, PathBuf, &[SourceEntry]) =
        match snapshot.map(|x| &x.source) {
            Some(FomodSnapshotSource::Archive(a)) => (Some(a.as_ref()), src_dir.clone(), a.files()),
            Some(FomodSnapshotSource::Dir(d)) => (None, d.root().to_path_buf(), d.files()),
            None => match &arc_src {
                Some(a) => (Some(a), src_dir.clone(), a.files()),
                None => (None, archive.to_path_buf(), src.files()),
            },
        };
    let sizes: HashMap<String, u64> = listed.iter().map(|e| (norm(&e.path), e.size)).collect();
    // Files that are read: plugins, tables, Russian menus (an archive's are extracted first).
    let wanted = |folded: &str| {
        is_plugin(folded)
            || strings_file(folded).is_some()
            || menu_dest(folded).is_some_and(|(_, l, _)| l == "russian")
    };
    if let Some(a) = extract_from {
        let only: HashSet<String> = resolved
            .iter()
            .filter(|f| wanted(&norm(&f.dest)))
            .map(|f| norm(&f.source))
            .collect();
        if !only.is_empty() {
            a.extract(&src_dir, Some(&only), &|_, _| {}, &AtomicBool::new(false))
                .map_err(AppError::new)?;
        }
    }
    let files: Vec<Planned> = resolved
        .iter()
        .map(|f| Planned {
            dest: f.dest.clone(),
            folded: norm(&f.dest),
            local: root.join(&f.source),
            size: sizes.get(&norm(&f.source)).copied().unwrap_or(0),
        })
        .collect();

    // Who is «self»: the mod this would replace, and a mod whose folder is the archive itself.
    let mut skip: HashSet<String> = HashSet::new();
    skip.insert(fold_case(&name).into_owned());
    if is_dir {
        for m in build.mods {
            if m.path
                .as_deref()
                .is_some_and(|p| crate::install::same_dir(p, archive))
            {
                skip.insert(fold_case(&m.name).into_owned());
            }
        }
    }
    skip.remove(fold_case(&orig.name).as_ref());

    // «Уже стоит»: what the game loads now at each Data path, a loose copy (a copy inside a BSA
    // never counts), compared byte for byte. Readmes and the installer's own files do not count.
    let loaded: Vec<Option<PathBuf>> = files
        .iter()
        .map(|f| {
            if f.folded.starts_with("root/") {
                return None;
            }
            providers(build.job, &f.dest.replace('/', "\\"), &skip)
                .last()
                .map(|p| p.path.clone())
        })
        .collect();
    let considered: Vec<usize> = (0..files.len())
        .filter(|&i| !root_doc(&files[i].folded) && !files[i].folded.starts_with("fomod/"))
        .collect();
    let sizes_same = !considered.is_empty()
        && considered.iter().all(|&i| {
            loaded[i]
                .as_ref()
                .and_then(|p| std::fs::metadata(p).ok())
                .is_some_and(|m| m.len() == files[i].size)
        });
    // Every size matches: the other files of an archive are read too, to be sure.
    if sizes_same && let Some(a) = extract_from {
        let rest: HashSet<String> = considered
            .iter()
            .filter(|&&i| !wanted(&files[i].folded))
            .map(|&i| norm(&resolved[i].source))
            .collect();
        if !rest.is_empty() {
            a.extract(&src_dir, Some(&rest), &|_, _| {}, &AtomicBool::new(false))
                .map_err(AppError::new)?;
        }
    }
    let identical: Vec<bool> = files
        .iter()
        .zip(&loaded)
        .map(|(f, l)| l.as_ref().is_some_and(|l| same_bytes(&f.local, l)))
        .collect();
    input.already_in_build = sizes_same && considered.iter().all(|&i| identical[i]);
    let others_compared = extract_from.is_none() || sizes_same;

    // Tables of the archive by folded stem.
    let mut arch_tables: BTreeMap<String, (String, u32, LocalTables)> = BTreeMap::new();
    let mut tables_identical: HashMap<String, bool> = HashMap::new();
    for (fi, f) in files.iter().enumerate() {
        let Some((stem, kind)) = strings_file(&f.dest) else {
            continue;
        };
        let same = tables_identical
            .entry(fold_case(&stem).into_owned())
            .or_insert(true);
        *same &= identical[fi];
        let e = arch_tables
            .entry(fold_case(&stem).into_owned())
            .or_insert_with(|| (stem.clone(), 0, LocalTables::default()));
        if let Ok(d) = std::fs::read(&f.local) {
            e.1 += 1;
            e.2.tables[kind.index()] = Some(strings::parse_table(&d, kind));
        }
        // A loose copy of the same table above the original hides this one.
        let rel = f.dest.replace('/', "\\");
        if let Some(top) = providers(build.job, &rel, &skip).last()
            && top.rank > orig_rank
            && !eq_fold(&top.label, &orig.name)
        {
            input.strings_hidden.push((rel, top.label.clone()));
        }
    }
    // The build's archives (BSA) and menus, read when needed.
    let mut arch_files: Option<ArchiveFiles> = None;
    let mut menu_files: Option<collect::MenuFiles> = None;

    // Plugins.
    let mut plugin_names: Vec<String> = Vec::new();
    let mut walks: HashMap<String, (bool, PluginText)> = HashMap::new();
    for (fi, f) in files
        .iter()
        .enumerate()
        .filter(|(_, f)| is_plugin(&f.folded))
    {
        let plugin = f.dest.clone();
        plugin_names.push(plugin.clone());
        let translation = shape_of(&f.local);
        let stem = plugin
            .rsplit_once('.')
            .map_or(plugin.as_str(), |(s, _)| s)
            .to_string();
        let own_tables = arch_tables
            .get(&fold_case(&stem).into_owned())
            .map(|t| &t.2);
        let mut build_tables: Option<LocalTables> = None;
        let mut tables_missing = false;
        if translation.localized() && own_tables.is_none() {
            let arch = archives(&mut arch_files, build);
            let (t, found, _) = collect::tables_of(&stem, &build.job.index, arch, true);
            tables_missing = found.found == 0;
            build_tables = t;
        }
        let tables = own_tables.or(build_tables.as_ref());
        let walk = walk_file(
            &f.local,
            WalkOptions {
                tables,
                names: false,
            },
        )
        .unwrap_or_default();
        let text = walk.visible();
        walks.insert(
            fold_case(&stem).into_owned(),
            (translation.localized(), walk),
        );
        let provs = providers(build.job, &plugin, &skip);
        let target = match find_root_file(&orig_dir, &plugin) {
            Some(p) => Some(CopyIn {
                mod_name: orig.name.clone(),
                shape: shape_of(&p),
            }),
            None => provs.first().map(|p| CopyIn {
                mod_name: p.label.clone(),
                shape: shape_of(&p.path),
            }),
        };
        let top = provs.last();
        let winner = top
            .filter(|w| {
                !target
                    .as_ref()
                    .is_some_and(|t| eq_fold(&t.mod_name, &w.label))
            })
            .map(|w| CopyIn {
                mod_name: w.label.clone(),
                shape: shape_of(&w.path),
            });
        let hidden_by = top
            .filter(|w| w.rank > orig_rank && !eq_fold(&w.label, &orig.name))
            .map(|w| {
                let tool = names::tool_output(&plugin, &w.label);
                HiderIn {
                    mod_name: w.label.clone(),
                    eslifier: tool == Some("eslifier"),
                    can_go_above: w.kind == OriginKind::Mod && tool.is_none(),
                    priority: u32::try_from(w.rank).unwrap_or(u32::MAX),
                }
            });
        input.plugins.push(PluginCheckIn {
            plugin,
            translation,
            text,
            tables_missing,
            target,
            winner,
            hidden_by,
            identical: identical[fi],
        });
    }

    // Strings tables.
    for (key, (stem, n, tables)) in &arch_tables {
        let (plugin, localized, walk) = if let Some((loc, w)) = walks.get(key) {
            let name = plugin_names
                .iter()
                .find(|p| p.rsplit_once('.').is_some_and(|(s, _)| eq_fold(s, stem)))
                .cloned()
                .unwrap_or_else(|| stem.clone());
            (Some(name), *loc, Some(w.clone()))
        } else {
            // The build's plugin of that stem (the copy the game loads).
            let found = ["esm", "esp", "esl"].iter().find_map(|ext| {
                let n = format!("{stem}.{ext}");
                let provs = providers(build.job, &n, &skip);
                provs.last().map(|p| (n, p.path.clone()))
            });
            match found {
                Some((n, path)) => {
                    let s = shape_of(&path);
                    let w = s.localized().then(|| {
                        walk_file(
                            &path,
                            WalkOptions {
                                tables: Some(tables),
                                names: false,
                            },
                        )
                        .unwrap_or_default()
                    });
                    (Some(n), s.localized(), w)
                }
                None => (None, false, None),
            }
        };
        let mut check = ri::strings_check(
            plugin.as_deref().unwrap_or(stem),
            *n,
            localized,
            walk.as_ref(),
            tables,
        );
        check.identical = tables_identical.get(key).copied().unwrap_or(false);
        input.strings.push(StringsIn {
            check,
            stem: stem.clone(),
            plugin_found: plugin.is_some(),
        });
    }

    // Menus and everything else.
    let stems = rr::stems(
        build
            .job
            .active
            .iter()
            .map(|(n, _)| n.as_str())
            .chain(plugin_names.iter().map(String::as_str)),
    );
    let mut others = (0usize, 0usize);
    for (fi, f) in files.iter().enumerate() {
        if is_plugin(&f.folded) || strings_file(&f.dest).is_some() {
            continue;
        }
        if let Some((base, lang, file)) = menu_dest(&f.dest) {
            if lang != "russian" {
                input.menu_others.push(file);
                continue;
            }
            let data = std::fs::read(&f.local).unwrap_or_default();
            let arch = archives(&mut arch_files, build);
            let all = menu_files.get_or_insert_with(|| collect::menu_files(&build.job.index, arch));
            let english = all
                .get(&base)
                .and_then(|l| l.get("english"))
                .and_then(|en| {
                    collect::read_found(
                        en,
                        arch,
                        doryx_insight::mcm_helper::MAX_TRANSLATION_BYTES as u64,
                    )
                    .ok()
                })
                .map(|d| doryx_insight::mcm_helper::translations(&d));
            let shown = f.dest.replace('/', "\\");
            let mut m = ri::menu_check(
                &shown,
                &base,
                &data,
                english.as_ref(),
                stems.contains(&base),
            );
            m.identical = identical[fi];
            input.menus.push(m);
            continue;
        }
        if root_doc(&f.folded) || f.folded.starts_with("fomod/") {
            continue;
        }
        input.scripts_or_settings |= script_or_setting(&f.folded);
        input.other_files.push(f.dest.replace('/', "\\"));
        others.1 += 1;
        if identical[fi] {
            others.0 += 1;
        }
    }
    if others_compared && others.1 > 0 {
        input.other_identical = Some(others);
    }

    // Generated outputs that copy names from these plugins.
    let translated: Vec<&str> = input
        .plugins
        .iter()
        .filter(|p| p.target.is_some())
        .map(|p| p.plugin.as_str())
        .chain(
            input
                .strings
                .iter()
                .filter(|s| s.plugin_found)
                .map(|s| s.check.plugin.as_str()),
        )
        .collect();
    if !translated.is_empty() {
        for (active, _) in &build.job.active {
            let provs = providers(build.job, active, &HashSet::new());
            let Some(w) = provs.last() else { continue };
            let Some(tool) = names::tool_output(active, &w.label)
                .filter(|t| *t == "synthesis" || *t == "dyndolod")
            else {
                continue;
            };
            if input.regen_after.iter().any(|t| t == tool) {
                continue;
            }
            if compare::header_masters(&w.path).is_some_and(|m| {
                m.iter()
                    .any(|m| translated.iter().any(|t| m.eq_ignore_ascii_case(t)))
            }) {
                input.regen_after.push(tool.to_string());
            }
        }
    }
    let out = ri::plan(input);
    Ok((
        out.plan,
        PlanFacts {
            above_copy: out.above_copy,
            above_refused: out.above_refused,
            esl_fix: out.esl_fix,
            nexus: facts_nexus,
            esl_fix_above: out.esl_fix_above,
            above_consent: out.above_consent,
        },
    ))
}

/// The build's loaded archives, read once.
fn archives<'a>(slot: &'a mut Option<ArchiveFiles>, build: &PlanBuild<'_>) -> &'a ArchiveFiles {
    slot.get_or_insert_with(|| ArchiveFiles::read(build.job, build.bsa_cache))
}

/// A folder under `root`, any case.
fn find_dir_ci(root: &Path, name: &str) -> Option<PathBuf> {
    let direct = root.join(name);
    if direct.is_dir() {
        return Some(direct);
    }
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .find(|e| e.path().is_dir() && e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

/// Sets the light flag (0x200) in the TES4 header of the plugin file (written anew, so a hard
/// link of «Склад» is never changed in place).
pub fn set_light_flag(path: &Path) -> Result<(), String> {
    let mut data = std::fs::read(path).map_err(|e| e.to_string())?;
    if data.len() < 24 || &data[0..4] != b"TES4" {
        return Err("это не плагин".into());
    }
    let flags = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) | compare::FLAG_LIGHT;
    data[8..12].copy_from_slice(&flags.to_le_bytes());
    doryx_core::fsutil::atomic_write(path, &data).map_err(|e| e.to_string())
}

/// Ends a refused operation without an event.
fn refuse(op: crate::timeline::TimelineOp<'_>, e: AppError) -> AppResult<InstallResult> {
    op.discard();
    Err(e)
}

/// Removes a folder on drop.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn busy() -> AppError {
    AppError::new("DXMod уже меняет файлы русификатора. Дождитесь окончания.")
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// A meta.ini version that says something (MO2's install date is none).
fn real_version(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|v| !v.is_empty() && !doryx_insight::versions::is_date_version(v))
        .map(str::to_string)
}

impl Core {
    /// Mods known as translations of `original` in the active profile: DXMod's installs for it
    /// and the radar's `translatedBy` of its row.
    fn ru_known_translations(&self, original: &str) -> Vec<String> {
        let Ok((id, inst, profile)) =
            self.with_session(|s| Ok((s.id, s.instance.dir.clone(), s.profile.name.clone())))
        else {
            return Vec::new();
        };
        let mut out: Vec<String> = read_translations_all(&self.paths.data_dir)
            .get(&hidden_key(&inst, &profile))
            .into_iter()
            .flatten()
            .filter(|r| eq_fold(&r.for_mod, original))
            .map(|r| r.mod_name.clone())
            .collect();
        let st = lock(&self.ru_radar.st);
        if st.session == Some(id)
            && let Some(row) = st
                .report
                .as_ref()
                .and_then(|r| r.mods.iter().find(|m| eq_fold(&m.name, original)))
        {
            out.extend(row.translated_by.iter().cloned());
        }
        out
    }

    /// The plan and its facts for `installTranslation`.
    fn ru_plan(
        &self,
        archive: &str,
        for_mod_id: u32,
        name: Option<&str>,
        fomod_session: Option<&str>,
    ) -> AppResult<(RuInstallPlan, PlanFacts)> {
        let archive = PathBuf::from(archive.trim());
        // A finished FOMOD session of this archive: its files are planned (the session stays).
        let fomod = match fomod_session.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => {
                let snap = self.fomod_snapshot(sid)?;
                if snap.core_session != self.with_session(|s| Ok(s.id))? {
                    return Err(AppError::new(
                        "Профиль сменился после запуска установщика FOMOD. Начните установку заново.",
                    ));
                }
                Some((sid.to_string(), snap))
            }
            None => None,
        };
        let original = self.with_session(|s| {
            s.ids.name(for_mod_id).map(str::to_string).ok_or_else(|| {
                AppError::new("Мод не найден — список модов обновился, откройте радар заново.")
            })
        })?;
        let (_, job) = self.ru_job(Duration::from_secs(30))?;
        let (mods, mods_dir) =
            self.with_session(|s| Ok((s.profile.mods.clone(), s.instance.paths.mods.clone())))?;
        let existing = self.existing_mods()?;
        let ours = self.ru_known_translations(&original);
        let dxmod = self.with_session(|s| Ok(crate::recovery::instance_data_dir(&s.instance))).ok();
        static N: AtomicU64 = AtomicU64::new(0);
        let staging = self.paths.data_dir.join("staging").join(format!(
            "ru-plan-{:x}-{}-{}",
            chrono::Utc::now().timestamp_millis(),
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _clean = RemoveOnDrop(staging.clone());
        let _task = self
            .events
            .task(TASK_TRANSLATION, "Русификатор: проверяю перевод");
        let build = PlanBuild {
            job: &job,
            mods: &mods,
            mods_dir: &mods_dir,
            existing: &existing,
            bsa_cache: &self.vdata.bsa_cache,
            ours: &ours,
            dxmod_dir: dxmod.as_deref(),
        };
        plan_translation(
            &build,
            &archive,
            for_mod_id,
            &original,
            &staging,
            name,
            fomod.as_ref().map(|(sid, snap)| (sid.as_str(), snap)),
        )
    }

    /// `planTranslationInstall`: read-only. `name`: the mod name the owner typed (`None` = the
    /// suggestion); `existing`, `blocked` and `needsConsent` are for that name.
    pub fn plan_translation_install(
        &self,
        archive: &str,
        for_mod_id: u32,
        name: Option<&str>,
        fomod_session: Option<&str>,
    ) -> AppResult<RuInstallPlan> {
        self.wait_ready();
        let (mut plan, _) = self.ru_plan(archive, for_mod_id, name, fomod_session)?;
        // The plan says it too when the click would be refused now.
        if plan.blocked.is_none()
            && let Some(r) = self.ru_install_refusal()
        {
            plan.warnings.insert(0, r);
        }
        Ok(plan)
    }

    /// Why a translation cannot be installed or removed now (Russian); `None` when it can.
    pub(crate) fn ru_install_refusal(&self) -> Option<String> {
        self.ru_refusal("переводы в нём DXMod не ставит и не убирает")
    }

    /// `installTranslation`: the click is the consent (see the module docs).
    pub fn install_translation(
        self: &Arc<Self>,
        req: RuInstallRequest,
    ) -> AppResult<InstallResult> {
        self.wait_ready();
        // One «Машина времени» event for the whole install (installMod's own is part of it).
        let mut op = self.timeline_op(TimelineEventKind::Install);
        if let Some(r) = self.ru_install_refusal() {
            op.discard();
            return Err(AppError::new(r));
        }
        let _one = match self.ru_radar.write_lock.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                op.discard();
                return Err(busy());
            }
        };
        if Path::new(req.archive.trim()).is_dir() {
            return refuse(
                op,
                AppError::new("Перевод ставится из архива (7z, zip или rar), а не из папки."),
            );
        }
        // The plan of the name asked for: whatever it blocks is refused.
        let session = req
            .fomod_session
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (plan, facts) =
            match self.ru_plan(&req.archive, req.for_mod_id, Some(&req.name), session) {
                Ok(x) => x,
                Err(e) => return refuse(op, e),
            };
        if let Some(b) = &plan.blocked {
            return refuse(op, AppError::new(b.clone()));
        }
        if plan.fomod && plan.fomod_session.is_none() {
            return refuse(
                op,
                AppError::new(
                    "У этого перевода установщик FOMOD — сначала пройдите его шаги, затем поставьте перевод.",
                ),
            );
        }
        let above = req.place_above_copies && facts.above_copy.is_some();
        if req.place_above_copies
            && !above
            && let Some(why) = &facts.above_refused
        {
            return refuse(op, AppError::new(why.clone()));
        }
        // The «выше копии» lines matter only when the translation goes above the copy.
        let needed: Vec<&String> = plan
            .needs_consent
            .iter()
            .filter(|l| above || !facts.above_consent.contains(l))
            .collect();
        if !needed.is_empty() && !req.accept_warnings {
            return refuse(
                op,
                AppError::new(format!(
                    "Сначала подтвердите: {}.",
                    needed
                        .iter()
                        .map(|l| l.as_str())
                        .collect::<Vec<_>>()
                        .join("; ")
                )),
            );
        }
        let name = plan.name.clone();
        let anchor = match (&facts.above_copy, above) {
            (Some(copy), true) => copy.clone(),
            _ => plan.original.clone(),
        };
        let mut esl_fix = facts.esl_fix.clone();
        if above {
            esl_fix.extend(facts.esl_fix_above.iter().cloned());
        }
        let (mods_dir, inst, profile, exists, original_version) = self.with_session(|s| {
            let orig = s.profile.find_mod(&plan.original).filter(|m| m.in_modlist);
            Ok((
                s.instance.paths.mods.clone(),
                s.instance.dir.clone(),
                s.profile.name.clone(),
                s.profile.find_mod(&name).is_some()
                    || find_dir_ci(&s.instance.paths.mods, &name).is_some(),
                orig.map(|m| m.meta.as_ref().and_then(|x| x.version.clone())),
            ))
        })?;
        let Some(original_version) = original_version else {
            return refuse(
                op,
                AppError::new(format!(
                    "Оригинала «{}» нет в списке модов профиля.",
                    plan.original
                )),
            );
        };
        let key = hidden_key(&inst, &profile);
        // The rules of an earlier install of this name go before new ones are added.
        let old_rules: Vec<String> = read_translations_all(&self.paths.data_dir)
            .get(&key)
            .and_then(|l| l.iter().find(|r| eq_fold(&r.mod_name, &name)))
            .map(|r| r.rules.clone())
            .unwrap_or_default();
        let source = req.source.clone();
        let version = source
            .as_ref()
            .and_then(|s| s.version.clone())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let replaced_before = lock(&self.install.last_replaced)
            .get(fold_case(&name).as_ref())
            .cloned();
        let res = self.install_mod(InstallRequest {
            archive: req.archive.trim().to_string(),
            name: name.clone(),
            mode: if exists {
                InstallModeArg::Replace
            } else {
                InstallModeArg::New
            },
            fomod_session: plan.fomod_session.clone(),
            enable: true,
            section: Some(String::new()),
            version: version.clone(),
            card: Some(false),
            bain_packages: None,
        })?;
        // The folder of the mod this install replaced (installMod moved it to dxmod\replaced).
        let previous = lock(&self.install.last_replaced)
            .get(fold_case(&res.mod_name).as_ref())
            .cloned()
            .filter(|p| exists && Some(p) != replaced_before.as_ref());
        #[cfg(test)]
        {
            let hook = lock(&self.ru_radar.after_install).clone();
            if let Some(h) = hook {
                h();
            }
        }
        let mod_dir =
            find_dir_ci(&mods_dir, &res.mod_name).unwrap_or_else(|| mods_dir.join(&res.mod_name));
        // Remembered at once: a failure below is rolled back from this entry.
        let meta = std::fs::read(mod_dir.join("meta.ini"))
            .ok()
            .map(|d| doryx_core::MetaIni::parse(&d));
        let rec = TranslationRecord {
            mod_name: res.mod_name.clone(),
            for_mod: plan.original.clone(),
            nexus_mod_id: source
                .as_ref()
                .map(|s| s.nexus_mod_id)
                .or_else(|| meta.as_ref().and_then(crate::nexus::meta_page_id))
                .or_else(|| facts.nexus.as_ref().and_then(|n| n.mod_id)),
            file_id: source
                .as_ref()
                .and_then(|s| s.file_id)
                .or_else(|| facts.nexus.as_ref().and_then(|n| n.file_id)),
            version: version
                .or_else(|| real_version(meta.as_ref().and_then(|m| m.version.as_deref())))
                .or_else(|| facts.nexus.as_ref().and_then(|n| n.version.clone())),
            original_version: original_version
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            installed_at: now_iso(),
            rules: Vec::new(),
            esl_fix: esl_fix.clone(),
        };
        self.ru_remember(&key, &mods_dir, Some(rec), None);
        for id in &old_rules {
            if let Err(e) = self.remove_sort_rule(id) {
                self.log(&format!("ru-translation: old rule {id} not removed: {e}"));
            }
        }
        let mut rules: Vec<String> = Vec::new();
        let done = self.ru_finish_translation(
            &res.mod_name,
            &mod_dir,
            &esl_fix,
            &anchor,
            &plan.original,
            &mut rules,
        );
        let placement = match done {
            Ok(p) => p,
            Err(e) => {
                let undone =
                    self.ru_rollback_translation(&key, &res.mod_name, &rules, previous.as_deref());
                op.always();
                op.set_title(format!("Перевод не поставлен: {}", res.mod_name));
                op.set_detail(Some(undone.clone()));
                drop(op);
                self.events.mods_changed();
                self.request_rebuild();
                self.sort_list_changed();
                lock(&self.ru_radar.st).wanted = true;
                return Err(AppError::new(format!(
                    "{}. {undone}",
                    e.0.trim_end_matches('.')
                )));
            }
        };
        self.ru_remember(&key, &mods_dir, None, Some((&res.mod_name, rules)));
        op.always();
        op.set_title(format!("Перевод: {}", res.mod_name));
        op.set_detail(Some(format!("Для «{}». {placement}", plan.original)));
        drop(op);
        self.log(&format!(
            "ru-translation: «{}» for «{}» ({placement}; ESL on {esl_fix:?})",
            res.mod_name, plan.original
        ));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        // The radar reruns on the new index.
        lock(&self.ru_radar.st).wanted = true;
        Ok(InstallResult {
            placement: Some(placement),
            // A translation's page is no mod to search pair patches for.
            nexus_mod_id: None,
            ..res
        })
    }

    /// `translations.json` of the profile `key`: `rec` replaces the entry of its mod name (and
    /// entries whose folder is gone are dropped); `rules` sets the rules of an entry.
    fn ru_remember(
        &self,
        key: &str,
        mods_dir: &Path,
        rec: Option<TranslationRecord>,
        rules: Option<(&str, Vec<String>)>,
    ) {
        let mut all = read_translations_all(&self.paths.data_dir);
        let list = all.entry(key.to_string()).or_default();
        if let Some(rec) = rec {
            list.retain(|r| {
                !eq_fold(&r.mod_name, &rec.mod_name) && find_dir_ci(mods_dir, &r.mod_name).is_some()
            });
            list.push(rec);
            list.sort_by_key(|r| r.mod_name.to_lowercase());
        }
        if let Some((name, ids)) = rules
            && let Some(r) = list.iter_mut().find(|r| eq_fold(&r.mod_name, name))
        {
            r.rules = ids;
        }
        if list.is_empty() {
            all.remove(key);
        }
        if let Err(e) = write_translations_all(&self.paths.data_dir, &all) {
            self.log(&format!("ru-translation: {e}"));
        }
    }

    /// After `installMod`: the light flag on the installed copy, the place right after
    /// `anchor`, the sort rules (their ids go to `rules` as they are added). Returns the
    /// placement text.
    fn ru_finish_translation(
        self: &Arc<Self>,
        name: &str,
        mod_dir: &Path,
        esl_fix: &[String],
        anchor: &str,
        original: &str,
        rules: &mut Vec<String>,
    ) -> AppResult<String> {
        // The light flag on the translation's own copy only (§8).
        for p in esl_fix {
            let path = find_root_file(mod_dir, p).unwrap_or_else(|| mod_dir.join(p));
            set_light_flag(&path).map_err(|e| {
                AppError::new(format!("Флаг ESL на «{p}» поставить не удалось: {e}"))
            })?;
        }
        #[cfg(test)]
        if self.ru_radar.fail_place.load(Ordering::Relaxed) {
            return Err(AppError::new("тестовый сбой: место в списке не записано"));
        }
        let placement = self.ru_place_translation(name, anchor, original)?;
        // Sort rules that keep it there.
        let mut targets = vec![original.to_string()];
        if !eq_fold(anchor, original) {
            targets.push(anchor.to_string());
        }
        for t in targets {
            let r = self
                .add_sort_rule(NewSortRule {
                    kind: "mod".into(),
                    subject: name.to_string(),
                    relation: "below".into(),
                    target: t,
                    note: Some(RULE_NOTE.into()),
                })
                .map_err(|e| AppError::new(format!("Правило сортировки не добавлено: {e}")))?;
            rules.push(r.id);
        }
        Ok(placement)
    }

    /// Undoes an install that failed after `installMod`, in an order that never leaves a list
    /// line without its folder:
    /// 1. while MO2, the game or a tool runs nothing is touched (the mod stays installed and
    ///    remembered, so «Убрать перевод» can take it out later);
    /// 2. the mod's line leaves `modlist.txt` (when that cannot be written, the folder stays and
    ///    the mod stays installed and remembered);
    /// 3. the rules added go, the entry goes;
    /// 4. the folder moves to `dxmod\replaced` (when it cannot, it stays where it is, unlisted).
    ///
    /// `previous`: where `installMod` put the folder of the mod this install replaced (never
    /// restored; the note names it). Returns the Russian note of the state left.
    fn ru_rollback_translation(
        self: &Arc<Self>,
        key: &str,
        name: &str,
        rules: &[String],
        previous: Option<&Path>,
    ) -> String {
        let prev = previous
            .map(|p| format!(" Прежний «{name}» лежит в {}.", p.display()))
            .unwrap_or_default();
        let kept = |why: &str| {
            format!(
                "Отменить установку не удалось: {why} Мод «{name}» остался в списке модов и в папке mods — уберите его кнопкой «Убрать перевод» или выключите в списке модов.{prev}"
            )
        };
        // The entry stays (with the rules added so far) whenever the mod stays installed.
        let keep_entry =
            || self.ru_remember(key, Path::new(""), None, Some((name, rules.to_vec())));
        // 1. Nothing is touched while the build is in use.
        if let Some(why) = self.ru_install_refusal() {
            keep_entry();
            self.log(&format!("ru-translation: «{name}» not rolled back: {why}"));
            return kept(&why);
        }
        // 2. The list first.
        let listed = (|| -> AppResult<()> {
            let guard = self.begin_list_write()?;
            self.with_session_mut(|s| {
                s.instance.ensure_mo2_not_running()?;
                let mut mods = s.profile.mods.clone();
                mods.retain(|m| !eq_fold(&m.name, name));
                for (i, m) in mods.iter_mut().enumerate() {
                    m.priority = i as u32;
                }
                s.instance.write_modlist(&s.profile.name, &mods)?;
                s.profile = s.instance.load_profile(Some(&s.profile.name))?;
                s.generation += 1;
                s.rebuild_plugins();
                s.sizes_done = false;
                Ok(())
            })?;
            drop(guard);
            Ok(())
        })();
        if let Err(e) = listed {
            keep_entry();
            self.log(&format!("ru-translation: «{name}» not rolled back: {e}"));
            return kept(&format!("список модов не записан ({e})."));
        }
        // 3. Its rules and its entry.
        for id in rules {
            if let Err(e) = self.remove_sort_rule(id) {
                self.log(&format!(
                    "ru-translation: rollback: rule {id} not removed: {e}"
                ));
            }
        }
        let mut all = read_translations_all(&self.paths.data_dir);
        if let Some(l) = all.get_mut(key) {
            l.retain(|r| !eq_fold(&r.mod_name, name));
            if l.is_empty() {
                all.remove(key);
            }
        }
        if let Err(e) = write_translations_all(&self.paths.data_dir, &all) {
            self.log(&format!("ru-translation: {e}"));
        }
        // 4. The folder, out of the list already.
        let moved = self
            .with_session(|s| {
                Ok((
                    find_dir_ci(&s.instance.paths.mods, name),
                    crate::recovery::instance_data_dir(&s.instance),
                ))
            })
            .map(|(dir, dxmod)| {
                let dir = dir?;
                let aside = super::write::aside_dir(&dxmod, name);
                Some(
                    aside
                        .parent()
                        .map(std::fs::create_dir_all)
                        .transpose()
                        .and_then(|_| std::fs::rename(&dir, &aside))
                        .map(|_| aside)
                        .map_err(|e| (dir, e)),
                )
            })
            .ok()
            .flatten();
        // The session forgets the moved folder (an unlisted folder is still a mod of the profile).
        if let Err(e) = self.with_session_mut(|s| {
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            s.generation += 1;
            s.rebuild_plugins();
            s.sizes_done = false;
            Ok(())
        }) {
            self.log(&format!(
                "ru-translation: profile not reloaded after the rollback: {e}"
            ));
        }
        self.log(&format!("ru-translation: «{name}» rolled back: {moved:?}"));
        match moved {
            Some(Ok(p)) => format!(
                "Установка отменена: мод «{name}» убран из списка и перенесён в {}.{prev}",
                p.display()
            ),
            Some(Err((dir, e))) => format!(
                "Установка отменена: мод «{name}» убран из списка, но его папку перенести не удалось ({e}) — она осталась в {}.{prev}",
                dir.display()
            ),
            None => format!("Установка отменена: мод «{name}» убран из списка.{prev}"),
        }
    }

    /// Moves `name` right after `anchor` (higher priority) and enables it. Returns the Russian
    /// placement text.
    fn ru_place_translation(
        self: &Arc<Self>,
        name: &str,
        anchor: &str,
        original: &str,
    ) -> AppResult<String> {
        let guard = self.begin_list_write()?;
        let text = self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            let before: Vec<String> = s.profile.mods.iter().map(|m| m.name.clone()).collect();
            let mut mods = s.profile.mods.clone();
            let from = mods
                .iter()
                .position(|m| eq_fold(&m.name, name))
                .ok_or_else(|| AppError::new(format!("Мод «{name}» не найден в списке после установки")))?;
            let mut entry = mods.remove(from);
            let was_enabled = entry.enabled;
            entry.enabled = true;
            let at = mods
                .iter()
                .position(|m| eq_fold(&m.name, anchor))
                .ok_or_else(|| AppError::new(format!("Мода «{anchor}» нет в списке")))?;
            let shown = mods[at].display_name.clone();
            mods.insert(at + 1, entry);
            for (i, m) in mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            let after: Vec<String> = mods.iter().map(|m| m.name.clone()).collect();
            if after != before || !was_enabled {
                s.instance.write_modlist(&s.profile.name, &mods)?;
                s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            }
            // The plugin headers may have changed too (the light flag).
            s.generation += 1;
            s.rebuild_plugins();
            s.sizes_done = false;
            Ok(if eq_fold(anchor, original) {
                format!("Сразу после «{shown}» (выше по приоритету), правило сортировки удержит его там")
            } else {
                format!("Сразу после копии в «{shown}» (выше оригинала и копии), правила сортировки удержат его там")
            })
        })?;
        drop(guard);
        Ok(text)
    }

    /// `removeTranslation`: see the module docs. Returns the report after a rescan.
    pub fn remove_translation(self: &Arc<Self>, mod_name: &str) -> AppResult<RuRadarReport> {
        self.wait_ready();
        let mut op = self.timeline_op(TimelineEventKind::Uninstall);
        let (inst, profile, dxmod) = self.with_session(|s| {
            Ok((
                s.instance.dir.clone(),
                s.profile.name.clone(),
                crate::recovery::instance_data_dir(&s.instance),
            ))
        })?;
        let mut all = read_translations_all(&self.paths.data_dir);
        let key = hidden_key(&inst, &profile);
        let Some(rec) = all
            .get(&key)
            .and_then(|l| l.iter().find(|r| eq_fold(&r.mod_name, mod_name.trim())))
            .cloned()
        else {
            op.discard();
            return Err(AppError::new(NOT_OURS));
        };
        if let Some(r) = self.ru_install_refusal() {
            op.discard();
            return Err(AppError::new(r));
        }
        let _one = match self.ru_radar.write_lock.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                op.discard();
                return Err(busy());
            }
        };
        let task = self.events.task_with_outcome(
            TASK_TRANSLATION,
            &format!("Русификатор: убираю «{}»", rec.mod_name),
            TaskOutcome::Failed,
        );
        let guard = self.begin_list_write()?;
        let moved = self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile_strict(s, crate::backup::reason::INSTALL)?;
            let mut mods = s.profile.mods.clone();
            let dir = mods
                .iter()
                .find(|m| eq_fold(&m.name, &rec.mod_name))
                .and_then(|m| m.path.clone())
                .or_else(|| find_dir_ci(&s.instance.paths.mods, &rec.mod_name));
            let aside = super::write::aside_dir(&dxmod, &rec.mod_name);
            let moved = match dir.as_ref().filter(|d| d.is_dir()) {
                Some(d) => match aside
                    .parent()
                    .map(std::fs::create_dir_all)
                    .transpose()
                    .and_then(|_| std::fs::rename(d, &aside))
                {
                    Ok(()) => {
                        mods.retain(|m| !eq_fold(&m.name, &rec.mod_name));
                        Some(aside)
                    }
                    Err(e) => {
                        // Another volume: the files stay; the mod is only disabled.
                        self.log(&format!(
                            "ru-translation: «{}» not moved ({e}): disabled in place",
                            rec.mod_name
                        ));
                        if let Some(m) = mods.iter_mut().find(|m| eq_fold(&m.name, &rec.mod_name)) {
                            m.enabled = false;
                        }
                        None
                    }
                },
                None => {
                    mods.retain(|m| !eq_fold(&m.name, &rec.mod_name));
                    None
                }
            };
            for (i, m) in mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            s.instance.write_modlist(&s.profile.name, &mods)?;
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            s.generation += 1;
            s.rebuild_plugins();
            s.sizes_done = false;
            Ok(moved)
        })?;
        drop(guard);
        for id in &rec.rules {
            if let Err(e) = self.remove_sort_rule(id) {
                self.log(&format!("ru-translation: rule {id} not removed: {e}"));
            }
        }
        if let Some(l) = all.get_mut(&key) {
            l.retain(|r| !eq_fold(&r.mod_name, &rec.mod_name));
            if l.is_empty() {
                all.remove(&key);
            }
        }
        if let Err(e) = write_translations_all(&self.paths.data_dir, &all) {
            self.log(&format!("ru-translation: {e}"));
        }
        op.always();
        op.set_title(format!("Перевод убран: {}", rec.mod_name));
        op.set_detail(Some(match &moved {
            Some(p) => format!(
                "Для «{}»: мод убран из списка и перенесён в {}",
                rec.for_mod,
                p.display()
            ),
            None => format!("Для «{}»: мод выключен", rec.for_mod),
        }));
        drop(op);
        self.log(&format!(
            "ru-translation: «{}» removed (moved: {moved:?})",
            rec.mod_name
        ));
        self.events.mods_changed();
        self.request_rebuild();
        self.sort_list_changed();
        task.set_outcome(Some(TaskOutcome::Done));
        drop(task);
        lock(&self.ru_radar.st).wanted = true;
        self.wait_background(Duration::from_secs(120));
        self.ru_scan_now()
    }

    /// Fills `translations` (and the original rows' `translatedBy`) from `translations.json`:
    /// entries whose mod folder is gone are left out. Takes the session.
    pub(crate) fn ru_fill_translations(&self, r: &mut RuRadarReport) {
        let Ok((inst, profile, mods_dir, mods)) = self.with_session(|s| {
            let mods: HashMap<String, (bool, Option<String>)> = s
                .profile
                .mods
                .iter()
                .filter(|m| m.in_modlist)
                .map(|m| {
                    (
                        fold_case(&m.name).into_owned(),
                        (m.enabled, m.meta.as_ref().and_then(|x| x.version.clone())),
                    )
                })
                .collect();
            Ok((
                s.instance.dir.clone(),
                s.profile.name.clone(),
                s.instance.paths.mods.clone(),
                mods,
            ))
        }) else {
            return;
        };
        let all = read_translations_all(&self.paths.data_dir);
        let Some(list) = all.get(&hidden_key(&inst, &profile)) else {
            r.translations.clear();
            return;
        };
        r.translations = list
            .iter()
            .filter(|t| find_dir_ci(&mods_dir, &t.mod_name).is_some())
            .map(|t| {
                let enabled = mods
                    .get(fold_case(&t.mod_name).as_ref())
                    .is_some_and(|m| m.0);
                let original = mods.get(fold_case(&t.for_mod).as_ref()).cloned();
                ri::installed_view(
                    &t.mod_name,
                    &t.for_mod,
                    t.nexus_mod_id,
                    t.file_id,
                    t.version.clone(),
                    t.original_version.clone(),
                    &t.installed_at,
                    enabled,
                    original,
                )
            })
            .collect();
        for t in r.translations.iter().filter(|t| t.enabled) {
            if let Some(row) = r.mods.iter_mut().find(|m| eq_fold(&m.name, &t.for_mod))
                && !row.translated_by.iter().any(|x| eq_fold(x, &t.mod_name))
            {
                row.translated_by.push(t.mod_name.clone());
            }
        }
    }
}
