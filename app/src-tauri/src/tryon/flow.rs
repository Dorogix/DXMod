//! «Примерочная»: the plan (§4.3), the start (§4.4), the launch and its after-run hook (§4.5) and
//! the recovery at open (§8).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ConflictIndex, Instance, LoadedProfile, ModKind, PluginList};
use doryx_insight::{ReqStatus, Requirement, SectionTarget};

use super::model::*;
use super::{
    FILE_VERSION, JPhase, LISTS, LastTryOn, TRY_ON_PROFILE, file_lock, guard_dir, guard_notes, idle_state, io_err, limits_of,
    mem_session, now_ms, overwrite, phase_message, place, stamp, work_root, writes,
};
use crate::api::{PluginLimits, PreflightIssue, SaveSummary};
use crate::error::{AppError, AppResult};
use crate::state::{Core, ModIds, QuickInfo, lock};

/// How long the after-launch steps wait for the try-on lock another window holds.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// The active profile as the try-on set starts from it.
pub(crate) struct SetSnap {
    pub inst: Arc<Instance>,
    pub dxmod: PathBuf,
    pub profile: LoadedProfile,
    pub plugins: PluginList,
    pub ids: ModIds,
    pub quick: HashMap<String, QuickInfo>,
    pub index: Option<Arc<ConflictIndex>>,
    pub game_version: Option<String>,
    pub saves_dir: Option<PathBuf>,
    pub my_games: Option<PathBuf>,
    pub locked: Vec<String>,
}

/// The tried mod.
#[derive(Debug, Clone)]
pub(crate) struct Tried {
    pub title: String,
    pub name: String,
    /// An installed mod of the active profile (else an archive).
    pub installed: bool,
    /// The mod folder (installed) or the staged folder (archive, once unpacked).
    pub dir: Option<PathBuf>,
    /// Files relative to the mod (archive: the install plan's destinations, `/`).
    pub files: Vec<(String, u64)>,
    pub archive: Option<PathBuf>,
    pub fomod: Option<String>,
    pub installed_as: Option<InstalledAs>,
    pub nexus: Option<crate::insight::NexusMeta>,
    pub requirements: Vec<Requirement>,
    pub section: Option<SectionTarget>,
    /// «Безопасное обновление» part 4: the installed mod the staged archive is a new version of.
    pub update: Option<TriedUpdate>,
}

/// The installed mod a try-on of kind `update` replaces.
#[derive(Debug, Clone)]
pub(crate) struct TriedUpdate {
    pub info: TryOnUpdate,
    pub display_name: String,
}

impl Tried {
    /// The installed mod an update replaces (its folder name).
    pub(crate) fn update_of(&self) -> Option<&str> {
        self.update.as_ref().map(|u| u.info.name.as_str())
    }
}

/// The title of a try-on: «Обновление «X»» for an update, else the tried mod's display name.
pub(crate) fn title_of(tried: &Tried, items: &[JItem]) -> String {
    match &tried.update {
        Some(u) => format!("Обновление «{}»", u.display_name),
        None => items.first().map_or(tried.title.clone(), |i| i.display_name.clone()),
    }
}

/// The text of a fixed «instead» item: the installed version an update replaces.
pub(crate) const OLD_VERSION_PLACEMENT: &str = "Прежняя версия — выключена на время примерки";

/// The try-on set computed on a profile.
pub(crate) struct Computed {
    pub placed: place::Placed,
    pub items: Vec<JItem>,
    pub slots: PluginLimits,
    /// A master that no mod of the build provides: the game would crash at load and no tick
    /// resolves it (the plan's `blocked`).
    pub hard_block: Option<String>,
    /// What the owner's ticks resolve — a full slot limit, a master in a disabled mod, in a mod
    /// turned off «вместо», or not ticked in the plugin list: the plan's warnings, the start's
    /// refusal.
    pub problems: Vec<String>,
    pub suggestions: Vec<TryOnSuggestion>,
    pub warnings: Vec<String>,
    pub generators: Vec<TryOnGenerator>,
    pub issues: Vec<PreflightIssue>,
    pub staged_below: Option<String>,
}

impl Computed {
    /// The start's refusal: the hard block, else every problem the owner's ticks left.
    pub(crate) fn refusal(&self) -> Option<String> {
        self.hard_block.clone().or_else(|| (!self.problems.is_empty()).then(|| self.problems.join(" ")))
    }
}

/// A mod's share of files that shows the «вместо» suggestion, and the share that ticks it (%).
const OVERLAP_SHOWN: u32 = 50;
const OVERLAP_TICKED: u32 = 80;

/// Who has a master that the try-on load order lacks.
#[derive(Debug, Clone)]
enum Provider {
    /// A disabled mod: (folder name, display name).
    Disabled(String, String),
    /// A mod turned off «вместо» (display name).
    Instead(String),
    /// An enabled mod whose plugin is not ticked (its mod name).
    Inactive(String),
    /// Nobody.
    None,
}

/// A master missing for a plugin of the set.
#[derive(Debug, Clone)]
struct Missing {
    plugin: String,
    master: String,
    provider: Provider,
}

/// `Name 21X9` → `name` and `21x9` (the aspect-ratio tags the owner's variants differ by).
fn variant_stem(name: &str) -> (String, Option<String>) {
    let mut tag = None;
    let words: Vec<String> = name
        .split(|c: char| c.is_whitespace() || c == '_' || c == '-' || c == '(' || c == ')' || c == '[' || c == ']')
        .filter(|w| !w.is_empty())
        .filter_map(|w| {
            let l = w.to_lowercase();
            let is_tag = l
                .split_once('x')
                .is_some_and(|(a, b)| (1..=2).contains(&a.len()) && (1..=2).contains(&b.len()) && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit()));
            if is_tag {
                tag = Some(l);
                None
            } else {
                Some(l)
            }
        })
        .collect();
    (words.join(" "), tag)
}

fn has_root_dll(files: &[(String, u64)], dll: &str) -> bool {
    files.iter().any(|(f, _)| {
        let f = fold_case(&f.replace('/', "\\")).into_owned();
        f == format!("root\\{dll}")
    })
}

/// A unique folder name for a staged mod: free in the profile's list and in `mods\`.
fn unique_name(base: &str, profile: &LoadedProfile, mods_dir: &Path) -> String {
    let base = doryx_install::archive::layout::fix_directory_name(base).unwrap_or_else(|| "Мод".into());
    let taken = |n: &str| profile.mods.iter().any(|m| eq_fold(&m.name, n)) || mods_dir.join(n).exists();
    if !taken(&base) {
        return base;
    }
    (2..).map(|k| format!("{base} ({k})")).find(|n| !taken(n)).unwrap_or(base)
}

impl Core {
    /// The active profile for a try-on (never a test profile).
    pub(crate) fn tryon_snap(&self) -> AppResult<SetSnap> {
        self.with_session(|s| {
            if eq_fold(&s.profile.name, TRY_ON_PROFILE) || eq_fold(&s.profile.name, crate::hunt::TEST_PROFILE) {
                return Err(AppError::new(
                    "Сейчас открыт тестовый профиль DXMod. Переключитесь на свой профиль и начните примерку снова.",
                ));
            }
            let locked = self.settings.read(|st| {
                st.profile(&s.instance.dir, &s.profile.name).map(|p| p.locked_mods.clone()).unwrap_or_default()
            });
            Ok(SetSnap {
                inst: s.instance.clone(),
                dxmod: crate::recovery::instance_data_dir(&s.instance),
                profile: s.profile.clone(),
                plugins: s.plugins.clone(),
                ids: s.ids.clone(),
                quick: s.quick.clone(),
                index: s.index.clone(),
                game_version: s.game_version.clone(),
                saves_dir: crate::crashes::saves_dir(s, self.user_dirs.as_ref()),
                my_games: s.user_dirs(self.user_dirs.as_ref()).ok().map(|u| u.my_games),
                locked,
            })
        })
    }

    /// The tried mod of `source` (refusals of §11 for what is never tried).
    pub(crate) fn tryon_tried(&self, snap: &SetSnap, source: &TryOnSource) -> AppResult<Tried> {
        match source {
            TryOnSource::Mod { mod_id } => {
                let name = snap
                    .ids
                    .name(*mod_id)
                    .ok_or_else(|| AppError::new("Мод не найден (список устарел, обновите его)"))?
                    .to_string();
                let m = snap
                    .profile
                    .mods
                    .iter()
                    .find(|m| eq_fold(&m.name, &name))
                    .ok_or_else(|| AppError::new("Мод не найден (список устарел, обновите его)"))?;
                if m.is_separator {
                    return Err(AppError::new("Это разделитель — его не примеряют."));
                }
                if m.kind != ModKind::Regular {
                    return Err(AppError::new("Это не мод из папки модов — его не примеряют."));
                }
                if m.enabled {
                    return Err(AppError::new(format!(
                        "Этот мод уже включён в «{}» — примерять нечего.",
                        snap.profile.name
                    )));
                }
                let dir = m.path.clone().filter(|p| p.is_dir()).ok_or_else(|| {
                    AppError::new(format!("Мод «{}» пропал из папки модов — примерять нечего.", m.display_name))
                })?;
                if let Some((id, title)) =
                    doryx_sort::mods::shared::generator_output(&m.name, &|rel: &str| dir.join(rel).is_file())
                {
                    return Err(AppError::new(format!(
                        "Это вывод генератора ({}) — его не примеряют, а пересобирают.",
                        if title.is_empty() { id } else { title }
                    )));
                }
                let files = doryx_insight::files::list_mod_files(&dir);
                let requirements = self.get_mod_requirements(*mod_id).unwrap_or_default();
                Ok(Tried {
                    title: m.display_name.clone(),
                    name: m.name.clone(),
                    installed: true,
                    dir: Some(dir),
                    files,
                    archive: None,
                    fomod: None,
                    installed_as: None,
                    nexus: m.meta.as_ref().map(crate::insight::nexus_meta_of),
                    requirements,
                    section: None,
                    update: None,
                })
            }
            TryOnSource::Archive { archive, fomod_session } => self.tryon_tried_archive(snap, archive, fomod_session.as_deref(), None),
            TryOnSource::Update { archive, fomod_session, mod_id } => {
                // The installed mod (the refusals of an update).
                let gone = || AppError::new("Мод не найден (список устарел, обновите его)");
                let name = snap.ids.name(*mod_id).ok_or_else(gone)?.to_string();
                let m = snap.profile.mods.iter().find(|m| eq_fold(&m.name, &name)).ok_or_else(gone)?;
                if m.is_separator || m.kind == ModKind::Separator {
                    return Err(AppError::new("Это разделитель — у него нет версий, примерять обновление не для чего."));
                }
                if m.kind != ModKind::Regular {
                    return Err(AppError::new(format!(
                        "У «{}» нет своей папки в mods (это файл игры — DLC, Creation Club или плагин в папке Data): обновлять \
                         нечего.",
                        m.display_name
                    )));
                }
                if !m.path.as_ref().is_some_and(|p| p.is_dir()) {
                    return Err(AppError::new(format!("Мод «{}» пропал из папки модов — обновлять нечего.", m.display_name)));
                }
                let mut tried =
                    self.tryon_tried_archive(snap, archive, fomod_session.as_deref(), Some(format!("{} (обновление)", m.name)))?;
                // The new version as `planModUpdate` finds it.
                let path = tried.archive.clone().unwrap_or_default();
                let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let module = tried.fomod.as_deref().and_then(|sid| self.fomod_snapshot(sid).ok()).and_then(|s| s.module_version);
                let version_to = crate::update_plan::version_to(
                    &file,
                    doryx_install::archive::DownloadMeta::read_for(&path).as_ref(),
                    module.as_deref(),
                );
                tried.installed_as = None;
                tried.update = Some(TriedUpdate {
                    info: TryOnUpdate {
                        mod_id: *mod_id,
                        name: m.name.clone(),
                        display_name: Some(m.display_name.clone()),
                        version_from: m.meta.as_ref().and_then(|x| x.version.clone()).filter(|v| !v.trim().is_empty()),
                        version_to,
                    },
                    display_name: m.display_name.clone(),
                });
                Ok(tried)
            }
        }
    }

    /// The tried mod of an archive (kind `archive`, and the new version of kind `update`, whose
    /// staged folder is named `base`).
    fn tryon_tried_archive(&self, snap: &SetSnap, archive: &str, fomod_session: Option<&str>, base: Option<String>) -> AppResult<Tried> {
        let fomod = fomod_session.map(str::to_string).filter(|s| !s.trim().is_empty());
        let (path, files, suggested_base) = match &fomod {
            Some(sid) => {
                let (a, files, module) = self.fomod_session_plan(sid)?;
                let base = if module.trim().is_empty() {
                    doryx_install::archive::layout::parse_archive_name(
                        &a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    )
                    .0
                } else {
                    module
                };
                (a, files, base)
            }
            None => {
                let a = PathBuf::from(archive.trim());
                if !a.is_file() {
                    return Err(AppError::new(format!("Архив не найден: {}", a.display())));
                }
                let (files, suggested) = self.archive_files(&a)?;
                (a, files, suggested)
            }
        };
        let name = unique_name(&base.unwrap_or(suggested_base), &snap.profile, &snap.inst.paths.mods);
        let download = doryx_install::archive::DownloadMeta::read_for(&path);
        let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (id, file_id, version) = crate::install::archive_nexus(&file, &download.clone().unwrap_or_default());
        let installed_as = crate::install::NexusMods::of(&snap.profile.mods)
            .find(id, file_id, version.as_deref())
            .and_then(|m| {
                Some(InstalledAs {
                    mod_id: snap.ids.get(&m.name)?,
                    name: m.name.clone(),
                    enabled: m.enabled,
                    version: m.version.clone(),
                })
            });
        let nexus = crate::install::nexus_of(download.as_ref());
        let (requirements, section) = self
            .analyze_insight(&files, &|_: &str| None, &name, nexus)
            .unwrap_or_default();
        Ok(Tried {
            title: name.clone(),
            name,
            installed: false,
            dir: None,
            files,
            archive: Some(path),
            fomod,
            installed_as,
            nexus,
            requirements,
            section,
            update: None,
        })
    }

    /// The suggestions that do not depend on the chosen set (§4.3 item 2): disabled
    /// requirements, other variants of the same mod, another ENB preset, mods whose files the
    /// tried one shares.
    fn tryon_suggestions(
        &self,
        snap: &SetSnap,
        tried: &Tried,
        mods: &HashMap<String, &doryx_core::ModEntry>,
        index: &ConflictIndex,
    ) -> Vec<TryOnSuggestion> {
        let id_of = |n: &str| snap.ids.get(n);
        let mut suggestions: Vec<TryOnSuggestion> = Vec::new();
        // Requirements: disabled providers of what the tried mod needs.
        for r in &tried.requirements {
            if r.status != ReqStatus::Disabled {
                continue;
            }
            let Some(p) = r.provider.as_deref().filter(|p| !eq_fold(p, &tried.name)) else { continue };
            let Some(m) = mods.get(fold_case(p).as_ref()).filter(|m| !m.enabled) else { continue };
            let Some(mid) = id_of(&m.name) else { continue };
            push_suggestion(&mut suggestions, TryOnSuggestion {
                role: SuggestionRole::Requirement,
                mod_id: mid,
                name: m.name.clone(),
                reason: if r.id.starts_with("master:") {
                    format!("нужен как мастер {}", r.name)
                } else {
                    format!("нужен: {}", r.name)
                },
                checked: true,
            });
        }
        // «Вместо»: variants of the same mod, another ENB.
        let (stem, tag) = variant_stem(&tried.name);
        let tried_enb = has_root_dll(&tried.files, "d3d11.dll");
        let mut enabled: Vec<&&doryx_core::ModEntry> =
            mods.values().filter(|m| m.enabled && !eq_fold(&m.name, &tried.name)).collect();
        enabled.sort_by_key(|m| std::cmp::Reverse(m.priority));
        for m in enabled {
            let Some(mid) = id_of(&m.name) else { continue };
            let (s2, t2) = variant_stem(&m.name);
            if let (Some(tag), Some(t2)) = (&tag, &t2)
                && s2 == stem
                && !stem.is_empty()
            {
                let reason = if t2 != tag {
                    format!("другой вариант того же мода ({})", t2.to_uppercase())
                } else {
                    format!("тот же мод с той же пометкой ({}) — другая копия или версия", t2.to_uppercase())
                };
                push_suggestion(&mut suggestions, TryOnSuggestion {
                    role: SuggestionRole::Instead,
                    mod_id: mid,
                    name: m.name.clone(),
                    reason,
                    checked: true,
                });
                continue;
            }
            if tried_enb && m.path.as_ref().is_some_and(|p| p.join("Root").join("d3d11.dll").is_file()) {
                push_suggestion(&mut suggestions, TryOnSuggestion {
                    role: SuggestionRole::Instead,
                    mod_id: mid,
                    name: m.name.clone(),
                    reason: "тоже пресет ENB (Root\\d3d11.dll)".into(),
                    checked: true,
                });
            }
        }
        // Mods that share files with the tried one: shown from 50 % of THEIR files, ticked from
        // 80 %. For an installed tried mod the priority says who wins: «перекрывает» only when
        // the tried mod is above (its files win); otherwise the share is only «совпадает». A
        // staged archive mod is placed later: «совпадает».
        let tried_priority = tried
            .installed
            .then(|| mods.get(fold_case(&tried.name).as_ref()).map(|m| m.priority))
            .flatten();
        let mut per: HashMap<u32, u32> = HashMap::new();
        for (f, _) in &tried.files {
            let rel = f.replace('/', "\\");
            let low = fold_case(&rel);
            if low.starts_with("root\\") || low == "meta.ini" || low.starts_with("fomod\\") {
                continue;
            }
            for &o in index.providers(&rel).unwrap_or(&[]) {
                *per.entry(o).or_default() += 1;
            }
        }
        let mut found: Vec<(u32, u32)> = Vec::new();
        for (o, n) in per {
            let origin = &index.origins()[o as usize];
            if origin.kind != doryx_core::OriginKind::Mod {
                continue;
            }
            let total = index.stats(o).file_count.max(1);
            let pct = n * 100 / total;
            if pct >= OVERLAP_SHOWN {
                found.push((o, pct));
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.1));
        for (o, pct) in found.into_iter().take(10) {
            let name = &index.origins()[o as usize].name;
            let Some(m) = mods.get(fold_case(name).as_ref()).filter(|m| m.enabled) else { continue };
            let Some(mid) = id_of(&m.name) else { continue };
            let (reason, checked) = match tried_priority {
                Some(tp) if m.priority < tp => (format!("перекрывает {pct} % его файлов"), pct >= OVERLAP_TICKED),
                Some(_) => (format!("совпадает {pct} % файлов (его файлы важнее примеряемого)"), false),
                None => (format!("совпадает {pct} % файлов"), pct >= OVERLAP_TICKED),
            };
            push_suggestion(&mut suggestions, TryOnSuggestion {
                role: SuggestionRole::Instead,
                mod_id: mid,
                name: m.name.clone(),
                reason,
                checked,
            });
        }
        suggestions
    }

    /// The try-on set on `snap` (§4.3 items 2–4): suggestions, placement, slots, masters,
    /// checks, generators. `reqs` / `instead` (`ModRow.id`s): the owner's choice; `None` = the
    /// suggestions DXMod ticks. With DXMod's choice, a disabled mod that provides a missing
    /// master is ticked and the set computed once more, so it is in `items`.
    ///
    /// Only a master that NO mod of the build provides is a hard block (`hard_block`); a full
    /// slot limit and a master in a disabled or a «вместо» mod are resolved by the owner's ticks
    /// (`problems`: warnings of the plan, refusals of the start).
    #[allow(clippy::too_many_lines)]
    pub(crate) fn tryon_compute(
        self: &Arc<Self>,
        snap: &SetSnap,
        tried: &Tried,
        reqs: Option<&[u32]>,
        instead: Option<&[u32]>,
    ) -> AppResult<Computed> {
        let inst = &snap.inst;
        let mods = super::regular_mods(&snap.profile);
        let id_of = |n: &str| snap.ids.get(n);
        let index = match &snap.index {
            Some(i) => i.clone(),
            None => Arc::new(super::index_of(inst, &snap.profile)),
        };
        let mut suggestions = self.tryon_suggestions(snap, tried, &mods, &index);
        // An update: the installed mod is off as a fixed item, never a suggestion.
        if let Some(old) = tried.update_of() {
            suggestions.retain(|s| !eq_fold(&s.name, old));
        }
        // The chosen set.
        let owner = reqs.is_some();
        let names_of = |ids: &[u32]| -> Vec<String> { ids.iter().filter_map(|i| snap.ids.name(*i).map(str::to_string)).collect() };
        let mut reqs: Vec<String> = match reqs {
            Some(r) => names_of(r),
            None => suggestions
                .iter()
                .filter(|s| s.role == SuggestionRole::Requirement && s.checked)
                .map(|s| s.name.clone())
                .collect(),
        };
        let mut instead: Vec<String> = match instead {
            Some(r) => names_of(r),
            None => suggestions.iter().filter(|s| s.role == SuggestionRole::Instead && s.checked).map(|s| s.name.clone()).collect(),
        };
        if let Some(old) = tried.update_of() {
            instead.retain(|n| !eq_fold(n, old));
            reqs.retain(|n| !eq_fold(n, old));
        }
        for r in &reqs {
            match mods.get(fold_case(r).as_ref()) {
                Some(m) if !m.enabled && m.path.as_ref().is_some_and(|p| p.is_dir()) => {}
                _ => return Err(AppError::new(format!("«{r}» нельзя включить на время примерки: он уже включён или пропал."))),
            }
        }
        for r in &instead {
            if !mods.get(fold_case(r).as_ref()).is_some_and(|m| m.enabled) {
                return Err(AppError::new(format!("«{r}» нельзя выключить на время примерки: он не включён.")));
            }
        }
        let is_instead = |n: &str| instead.iter().any(|i| eq_fold(i, n));
        // An archive not unpacked yet: its plugins by extension.
        let archive_plugins: Vec<String> = if tried.dir.is_none() {
            tried
                .files
                .iter()
                .map(|(f, _)| f.clone())
                .filter(|f| !f.contains('/') && !f.contains('\\'))
                .filter(|f| {
                    let l = f.to_lowercase();
                    l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
                })
                .collect()
        } else {
            Vec::new()
        };
        let base_plugins: HashSet<String> = snap.plugins.plugins.iter().map(|p| fold_case(&p.name).into_owned()).collect();
        let rules = crate::sort::read_rules_for(inst, &snap.profile.name).unwrap_or_default();
        let loot = self.loot_dir();
        let log = |m: &str| self.log(m);
        let mut pass = 0;
        let (placed, slots, missing) = loop {
            // Placement on the profile.
            let mut enable: Vec<String> = reqs.clone();
            if tried.installed {
                enable.push(tried.name.clone());
            }
            let staged = (!tried.installed).then_some(tried.dir.as_ref()).flatten();
            let spec = place::SetSpec {
                enable,
                disable: instead.clone(),
                new_mod: staged.map(|d| place::NewMod {
                    name: tried.name.clone(),
                    dir: d.clone(),
                    section: tried.section.as_ref().filter(|s| s.exists).map(|s| s.section.clone()),
                    create_section: false,
                    replaces: tried.update_of().map(str::to_string),
                }),
            };
            let placed = place::place_set(inst, snap.profile.clone(), &base_plugins, &spec, &rules, &snap.locked, &loot, &log, true);
            let mut slots = limits_of(&placed.plugins);
            for p in &archive_plugins {
                if placed.plugins.find(p).is_none() {
                    if p.to_lowercase().ends_with(".esl") {
                        slots.light += 1;
                    } else {
                        slots.full += 1;
                    }
                }
            }
            // Masters of the set's plugins.
            let set_dirs: Vec<PathBuf> = std::iter::once(tried.dir.clone())
                .flatten()
                .chain(reqs.iter().filter_map(|r| mods.get(fold_case(r).as_ref()).and_then(|m| m.path.clone())))
                .collect();
            let active: HashSet<String> = placed
                .plugins
                .plugins
                .iter()
                .filter(|p| p.active || p.force_loaded)
                .map(|p| fold_case(&p.name).into_owned())
                .collect();
            let mut missing: Vec<Missing> = Vec::new();
            for p in placed.plugins.plugins.iter().filter(|p| p.active) {
                if !p.path.parent().is_some_and(|d| set_dirs.iter().any(|s| crate::launch::same_dir(d, s))) {
                    continue;
                }
                for m in &p.masters {
                    if active.contains(fold_case(m).as_ref()) || missing.iter().any(|x| eq_fold(&x.master, m)) {
                        continue;
                    }
                    let has = |x: &doryx_core::ModEntry| x.path.as_ref().is_some_and(|d| crate::launch::find_file_ci(d, m).is_some());
                    let provider = if let Some(e) = placed.plugins.find(m) {
                        // In the list but not ticked (a mod that stays enabled).
                        Provider::Inactive(e.origin_name.clone())
                    } else if let Some(x) = mods.values().find(|x| !x.enabled && !is_instead(&x.name) && has(x)) {
                        Provider::Disabled(x.name.clone(), x.display_name.clone())
                    } else if let Some(x) = mods.values().find(|x| is_instead(&x.name) && has(x)) {
                        Provider::Instead(x.display_name.clone())
                    } else {
                        Provider::None
                    };
                    missing.push(Missing { plugin: p.name.clone(), master: m.clone(), provider });
                }
            }
            if !owner && pass == 0 {
                // DXMod's choice: the providers of missing masters are ticked, the set computed once more.
                let mut added = false;
                for x in &missing {
                    if let Provider::Disabled(name, _) = &x.provider
                        && !reqs.iter().any(|r| eq_fold(r, name))
                        && let Some(mid) = id_of(name)
                    {
                        push_suggestion(&mut suggestions, TryOnSuggestion {
                            role: SuggestionRole::Requirement,
                            mod_id: mid,
                            name: name.clone(),
                            reason: format!("нужен как мастер {}", x.master),
                            checked: true,
                        });
                        reqs.push(name.clone());
                        added = true;
                    }
                }
                if added {
                    pass += 1;
                    continue;
                }
            }
            break (placed, slots, missing);
        };
        // What blocks the set, and what the owner's ticks resolve.
        let mut problems: Vec<String> = Vec::new();
        if slots.full > slots.full_max {
            problems.push(format!(
                "Полных плагинов будет {} из {} — игра не загрузит лишние. Отметьте «вместо» мод с полным плагином (подсказка \
                 «освобождает полный слот»), чтобы выключить его на время примерки.",
                slots.full, slots.full_max
            ));
            // Mods with a full plugin to free a slot.
            let full_mods: Vec<String> = placed
                .plugins
                .plugins
                .iter()
                .rev()
                .filter(|p| p.active && !p.is_light && !p.primary && !p.force_loaded)
                .map(|p| p.origin_name.clone())
                .filter(|o| !eq_fold(o, &tried.name) && !reqs.iter().any(|r| eq_fold(r, o)))
                .collect();
            for o in full_mods.into_iter().take(15) {
                if let Some(m) = mods.get(fold_case(&o).as_ref()).filter(|m| m.enabled)
                    && let Some(mid) = id_of(&m.name)
                {
                    push_suggestion(&mut suggestions, TryOnSuggestion {
                        role: SuggestionRole::Instead,
                        mod_id: mid,
                        name: m.name.clone(),
                        reason: "освобождает полный слот".into(),
                        checked: false,
                    });
                }
            }
        }
        if slots.light > slots.light_max {
            problems.push(format!(
                "Лёгких плагинов будет {} из {} — игра не загрузит лишние. Отметьте «вместо» мод с лёгкими плагинами, чтобы \
                 выключить его на время примерки.",
                slots.light, slots.light_max
            ));
        }
        let mut hard_block = None;
        for x in &missing {
            match &x.provider {
                Provider::Disabled(_, display) => problems.push(format!(
                    "Для «{}» нет мастера «{}» — игра вылетит при загрузке. Включите «{display}» на время примерки (галочка \
                     «нужен как мастер {}»).",
                    x.plugin, x.master, x.master
                )),
                Provider::Instead(display) => problems.push(format!(
                    "Мастер «{}» есть в «{display}», который выключен на время примерки, — снимите галочку.",
                    x.master
                )),
                Provider::Inactive(origin) => problems.push(format!(
                    "Мастер «{}» есть в «{origin}», но не отмечен в списке плагинов — отметьте его, иначе «{}» не загрузится.",
                    x.master, x.plugin
                )),
                Provider::None => {
                    hard_block.get_or_insert_with(|| {
                        format!(
                            "Для «{}» нет мастера «{}» — игра вылетит при загрузке. Такого мастера нет ни в одном моде сборки.",
                            x.plugin, x.master
                        )
                    });
                }
            }
        }
        // Items.
        let facts = place::plugin_facts(&placed.plugins);
        let plugins_of = |dir: Option<&PathBuf>, names: &[String]| -> Vec<TryOnPlugin> {
            let list: Vec<String> = match dir {
                Some(d) => place::root_plugins(d),
                None => names.to_vec(),
            };
            list.into_iter()
                .map(|n| {
                    let f = facts.get(fold_case(&n).as_ref()).cloned();
                    TryOnPlugin {
                        light: f.as_ref().map_or(n.to_lowercase().ends_with(".esl"), |f| f.0),
                        load_index: f.as_ref().and_then(|f| f.1.clone()),
                        after: f.and_then(|f| f.2),
                        name: n,
                    }
                })
                .collect()
        };
        let section_of = |name: &str| doryx_insight::sections::section_containing(&placed.mods, name);
        let size = |dir: &Path| crate::state::dir_size(dir);
        let mut items = Vec::new();
        let tried_placement = if let Some(u) = &tried.update {
            format!("На месте «{}»", u.display_name)
        } else if tried.installed {
            match section_of(&tried.name) {
                Some(s) => format!("На своём месте, раздел «{s}»"),
                None => "На своём месте".into(),
            }
        } else if let Some(p) = &placed.placement {
            p.clone()
        } else {
            match tried.section.as_ref() {
                Some(s) if s.exists => format!("Раздел «{}», в конце", s.section),
                _ => "Над выводами генераторов, как при установке".into(),
            }
        };
        let display = mods.get(fold_case(&tried.name).as_ref()).map_or(tried.title.clone(), |m| m.display_name.clone());
        items.push(JItem {
            role: TryOnRole::Tried,
            name: tried.name.clone(),
            display_name: display,
            staged: !tried.installed,
            placement: tried_placement,
            plugins: plugins_of(tried.dir.as_ref(), &archive_plugins),
            has_root: tried.files.iter().any(|(f, _)| fold_case(&f.replace('/', "\\")).starts_with("root\\")),
            size_bytes: tried.dir.as_deref().map_or_else(|| tried.files.iter().map(|f| f.1).sum(), size),
        });
        // An update: the installed version, off for the try-on (a fixed item).
        if let Some(u) = &tried.update
            && let Some(m) = mods.get(fold_case(&u.info.name).as_ref())
        {
            items.push(JItem {
                role: TryOnRole::Instead,
                name: m.name.clone(),
                display_name: m.display_name.clone(),
                staged: false,
                placement: OLD_VERSION_PLACEMENT.into(),
                plugins: Vec::new(),
                has_root: snap.quick.get(fold_case(&m.name).as_ref()).is_some_and(|q| q.has_root),
                size_bytes: m.path.as_deref().map_or(0, size),
            });
        }
        for r in &reqs {
            let Some(m) = mods.get(fold_case(r).as_ref()) else { continue };
            items.push(JItem {
                role: TryOnRole::Requirement,
                name: m.name.clone(),
                display_name: m.display_name.clone(),
                staged: false,
                placement: "На своём месте".into(),
                plugins: plugins_of(m.path.as_ref(), &[]),
                has_root: snap.quick.get(fold_case(&m.name).as_ref()).is_some_and(|q| q.has_root),
                size_bytes: m.path.as_deref().map_or(0, size),
            });
        }
        for r in &instead {
            let Some(m) = mods.get(fold_case(r).as_ref()) else { continue };
            items.push(JItem {
                role: TryOnRole::Instead,
                name: m.name.clone(),
                display_name: m.display_name.clone(),
                staged: false,
                placement: "Выключен на время примерки".into(),
                plugins: Vec::new(),
                has_root: snap.quick.get(fold_case(&m.name).as_ref()).is_some_and(|q| q.has_root),
                size_bytes: m.path.as_deref().map_or(0, size),
            });
        }
        let staged_below = if tried.installed {
            None
        } else {
            placed
                .mods
                .iter()
                .position(|m| eq_fold(&m.name, &tried.name))
                .and_then(|i| i.checked_sub(1))
                .map(|i| placed.mods[i].name.clone())
        };
        // Checks: what the set adds to the active profile's quick checks.
        let mut tprofile = snap.profile.clone();
        tprofile.mods = placed.mods.clone();
        let mem = mem_session(inst, tprofile, placed.plugins.clone(), &snap.ids, &snap.quick, snap.game_version.clone());
        let real: Vec<PreflightIssue> = self.quick_checks().unwrap_or_default().into_iter().map(|c| c.issue).collect();
        let tryon: Vec<PreflightIssue> = self.quick_checks_for(&mem).into_iter().map(|c| c.issue).collect();
        let issues = super::added_issues(&real, &tryon);
        // Generators.
        let set: Vec<(String, PathBuf)> = std::iter::once(tried.dir.clone().map(|d| (tried.name.clone(), d)))
            .flatten()
            .chain(reqs.iter().filter_map(|r| mods.get(fold_case(r).as_ref()).and_then(|m| Some((m.name.clone(), m.path.clone()?)))))
            .collect();
        let (out, codes) = self.tryon_pandora_selection();
        let exists = |p: &str| index.who_provides(p).is_some();
        let pandora_block = self.tryon_pandora_blocked(out.is_some());
        let notes = super::generators::plugin_notes(&super::generators::load_order(&placed.plugins), &placed.new_plugins);
        let mut generators = super::generators::needs(&set, &exists, &codes, &notes, false, pandora_block);
        if tried.dir.is_none() && !tried.files.is_empty() && generators.is_empty() {
            // An archive not unpacked: its Pandora inputs from the plan's paths.
            let anim = tried.files.iter().any(|(f, _)| {
                let l = fold_case(&f.replace('/', "\\")).into_owned();
                doryx_insight::regen::patch_path(&l).is_some() || (l.contains("\\animations\\") && l.ends_with("_list.txt") && l.contains("fnis_"))
            });
            if anim {
                generators.push(TryOnGenerator {
                    tool: GenTool::Pandora,
                    need: GenNeed::Maybe,
                    text: "В архиве есть анимации для Pandora. Без пересборки они могут не заработать — возможны Т-позы.".into(),
                    build: Some(TryOnBuild {
                        estimate_sec: Some(super::generators::PANDORA_ESTIMATE_SEC),
                        blocked: self.tryon_pandora_blocked(out.is_some()),
                    }),
                    built: false,
                });
            }
        }
        // Warnings.
        let tried_enb = has_root_dll(&tried.files, "d3d11.dll");
        let mut warnings = Vec::new();
        if let Some(d) = &tried.dir
            && let Some(why) = crate::hunt::excluded_reason(d).filter(|w| *w == "SKSE" || *w == "Address Library")
        {
            warnings.push(format!(
                "Это {why}: примерка разрешена, файлы Root копируются, а папка игры возвращается после игры. Проверьте, что \
                 версия подходит к игре."
            ));
        }
        if tried_enb
            && mods.values().any(|m| {
                m.enabled
                    && !is_instead(&m.name)
                    && m.path.as_ref().is_some_and(|p| p.join("Root").join("d3d11.dll").is_file())
            })
        {
            warnings.push("Два ENB вместе — файлы смешаются. Выключите другой пресет на время примерки.".into());
        }
        if !archive_plugins.is_empty() {
            warnings.push("Флаги плагинов архива (лёгкий или полный) и их мастера проверятся после распаковки.".into());
        }
        if let Some(a) = &tried.installed_as {
            warnings.push(format!(
                "Этот архив, похоже, уже установлен как «{}» (тот же мод Nexus{}). Примерить установленный мод?",
                a.name,
                a.version.as_deref().map(|v| format!(", версия {v}")).unwrap_or_default()
            ));
        }
        warnings.push(
            "Журналы SKSE и Papyrus общие; настройки, которые моды пишут прямо в «Мои документы» (например, OStim), DXMod \
             сохраняет перед игрой и возвращает после."
                .into(),
        );
        Ok(Computed {
            slots,
            hard_block,
            problems,
            suggestions,
            warnings,
            generators,
            issues,
            staged_below,
            items,
            placed,
        })
    }

    /// Why a try-on cannot start now (the hard runtime refusals of §4.3 item 6), if it cannot:
    /// another try-on (or one being settled after a crash, or a keep held after one), a hunt,
    /// the game / MO2 / a program of DXMod running, a restore or «Склад».
    pub(crate) fn tryon_block(&self, inst: &Instance, dxmod: &Path) -> Option<String> {
        if self.tryon.recovering.load(Ordering::SeqCst) {
            return Some("DXMod доводит прерванную примерку. Дождитесь окончания, затем начинайте новую.".into());
        }
        if let Some(j) = self.tryon_load(&inst.dir, dxmod).filter(|j| j.phase != JPhase::Done) {
            return Some(format!("Примерка уже идёт: «{}». Сначала решите, оставить его или выбросить.", j.title));
        }
        if let Ok(Some(_)) = std::fs::read(dxmod.join(crate::hunt::HUNT_FILE))
            .map(|d| serde_json::from_slice::<crate::hunt::HuntFile>(&d).ok().filter(|f| f.active))
        {
            return Some("Идёт охота на виновника вылета. Завершите её, затем начинайте примерку.".into());
        }
        if self.events.game().is_busy()
            || inst.mo2_process().ok().flatten().is_some()
            || crate::launch::GAME_PROCESSES.iter().any(|n| !self.procs.pids_by_name(n).is_empty())
        {
            return Some("Сначала закройте игру и MO2 — DXMod не готовит примерку, пока они открыты.".into());
        }
        // A launch, a restore or its repair, «Склад», a held keep, an extraction into a new mod.
        if let Err(e) = self.ensure_not_busy().and_then(|_| self.archives_writes_allowed()) {
            return Some(e.0);
        }
        None
    }

    /// Bytes of a save with its co-save.
    fn save_bytes(p: &Path) -> u64 {
        std::fs::metadata(p).map_or(0, |m| m.len()) + std::fs::metadata(p.with_extension("skse")).map_or(0, |m| m.len())
    }

    /// `planTryOn` (read-only): the set, suggestions, slots, checks, generator notes, saves,
    /// space and `blocked`. `blocked` holds only what no tick of the dialog resolves (see
    /// [`Core::tryon_block`], not enough space, a master no mod has); a full slot limit or a
    /// master in a disabled / «вместо» mod are `warnings`, and `startTryOn` re-checks the owner's
    /// actual ticks.
    pub fn plan_try_on(self: &Arc<Self>, source: &TryOnSource) -> AppResult<TryOnPlan> {
        self.wait_ready();
        let snap = self.tryon_snap()?;
        let tried = self.tryon_tried(&snap, source)?;
        let c = self.tryon_compute(&snap, &tried, None, None)?;
        let saves: Vec<SaveSummary> = snap.saves_dir.as_deref().map(crate::crashes::list_saves_in).unwrap_or_default();
        let default_save = saves.first().map(|s| s.file.clone());
        let save_bytes = default_save.as_deref().map_or(0, |f| Self::save_bytes(Path::new(f)));
        let archive_bytes: u64 = if tried.installed { 0 } else { tried.files.iter().map(|f| f.1).sum() };
        let copy_bytes = overwrite::size_of(&snap.inst.paths.overwrite) + archive_bytes;
        let (needs, free, space) = self.tryon_space(&snap.inst, &snap.dxmod, copy_bytes, save_bytes);
        let blocked = self.tryon_block(&snap.inst, &snap.dxmod).or(c.hard_block.clone()).or(space);
        let items: Vec<TryOnItem> = c
            .items
            .iter()
            .map(|i| TryOnItem {
                role: i.role,
                name: i.name.clone(),
                display_name: i.display_name.clone(),
                mod_id: if i.staged { None } else { snap.ids.get(&i.name) },
                staged: i.staged,
                placement: i.placement.clone(),
                plugins: i.plugins.clone(),
                has_root: i.has_root,
                size_bytes: i.size_bytes,
            })
            .collect();
        let mut warnings = c.problems.clone();
        warnings.extend(c.warnings);
        Ok(TryOnPlan {
            source: source.clone(),
            title: title_of(&tried, &c.items),
            items,
            suggestions: c.suggestions,
            installed_as: tried.installed_as.clone(),
            update: tried.update.as_ref().map(|u| u.info.clone()),
            issues: c.issues,
            generators: c.generators,
            slots: c.slots,
            saves,
            default_save,
            needs_bytes: needs,
            free_bytes: free,
            blocked,
            warnings,
        })
    }

    // --------------------------------------------------------------------------- start

    /// `startTryOn`: stages an archive (installer + FOMOD), builds «DXMod — Примерочная» from
    /// the active profile with one save, copies Overwrite; journal `tryon.json`. With `pandora`
    /// the try-on Pandora output is built right after (its failure is said in the message).
    /// Everything is checked again with the owner's actual ticks: a full slot limit or a master
    /// they leave unresolved refuses the start with what to tick.
    pub fn start_try_on(self: &Arc<Self>, opts: &TryOnOptions) -> AppResult<TryOnState> {
        self.wait_ready();
        let (inst, dxmod) = self.tryon_where()?;
        let st = {
            let _op = lock(&self.tryon.op);
            let _fl = file_lock(&dxmod)?;
            // Another DXMod window may have started or ended a try-on: the journal from disk.
            let _ = self.tryon_reload(&inst.dir, &dxmod);
            if let Some(b) = self.tryon_block(&inst, &dxmod) {
                return Err(AppError::new(b));
            }
            self.tryon_writes_allowed()?;
            let snap = self.tryon_snap()?;
            let tried = self.tryon_tried(&snap, &opts.source)?;
            // The seed save: one of the active profile's saves.
            let save = match &opts.save {
                Some(p) => {
                    let p = PathBuf::from(p);
                    let ok = snap.saves_dir.as_deref().is_some_and(|d| {
                        p.parent().is_some_and(|pp| eq_fold(&pp.to_string_lossy(), &d.to_string_lossy()))
                    });
                    if !ok || !p.is_file() {
                        return Err(AppError::new("Сохранение не найдено среди сохранений профиля."));
                    }
                    Some(p)
                }
                None => None,
            };
            // Space: the copies on the work root's volume, the save on the instance's.
            let save_bytes = save.as_deref().map_or(0, Self::save_bytes);
            let archive_bytes: u64 = if tried.installed { 0 } else { tried.files.iter().map(|f| f.1).sum() };
            let copy_bytes = overwrite::size_of(&inst.paths.overwrite) + archive_bytes;
            if let (_, _, Some(text)) = self.tryon_space(&inst, &dxmod, copy_bytes, save_bytes) {
                return Err(AppError::new(text));
            }
            // The set first, with the owner's ticks (an archive: checked again after unpacking).
            let pre = self.tryon_compute(&snap, &tried, Some(&opts.requirements), Some(&opts.instead))?;
            if let Some(b) = pre.refusal() {
                return Err(AppError::new(b));
            }
            let id = {
                let base = stamp();
                let root = work_root(&inst, &dxmod);
                let mut id = base.clone();
                let mut k = 2;
                let in_history = |id: &str| {
                    std::fs::read_dir(super::history_dir(&dxmod))
                        .into_iter()
                        .flatten()
                        .flatten()
                        .any(|e| e.file_name().to_string_lossy().ends_with(&format!("-{id}.json")))
                };
                while root.join(&id).exists() || in_history(&id) {
                    id = format!("{base}_{k}");
                    k += 1;
                }
                id
            };
            let work = work_root(&inst, &dxmod).join(&id);
            let mut j = Journal {
                version: FILE_VERSION,
                id: id.clone(),
                instance: inst.dir.display().to_string(),
                real_profile: snap.profile.name.clone(),
                profile: TRY_ON_PROFILE.into(),
                title: title_of(&tried, &pre.items),
                phase: JPhase::Preparing,
                step: Some(JStep::Started),
                source: opts.source.clone(),
                items: pre.items.clone(),
                work: work.display().to_string(),
                staged_below: pre.staged_below.clone(),
                archive: None,
                save: save.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()),
                base_hashes: Vec::new(),
                profile_made: false,
                pandora: None,
                pandora_settings: None,
                pandora_building: None,
                generators: pre.generators.clone(),
                runs: Vec::new(),
                guard_notes: Vec::new(),
                keep: None,
                keep_attempts: 0,
                discard: None,
                message: String::new(),
                started_ms: now_ms(),
                recovery: None,
                update: tried.update.as_ref().map(|u| u.info.clone()),
                update_folder_ms: tried
                    .update_of()
                    .and_then(|n| super::decide::folder_ms(&inst.paths.mods.join(n))),
                update_folder_print: tried
                    .update_of()
                    .and_then(|n| super::decide::folder_print(&inst.paths.mods.join(n))),
                update_lost: None,
            };
            j.message = phase_message(&j);
            *lock(&self.tryon.last) = None;
            std::fs::create_dir_all(&work).map_err(|e| io_err("рабочая папка примерки", e))?;
            self.tryon_save(&inst.dir, &dxmod, &j)?;
            self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
            let r = self.tryon_prepare(&mut j, &snap, tried, opts, save.as_deref());
            match r {
                Ok(()) => {}
                Err(e) if e.0 == super::CUT => return Err(e),
                Err(e) => {
                    self.log(&format!("tryon: start of «{}» failed: {e}", j.title));
                    self.tryon_cleanup_preparing(&inst, &dxmod, &j);
                    *lock(&self.tryon.cache) = Some((inst.dir.clone(), None));
                    self.tryon_emit(&idle_state(None));
                    return Err(e);
                }
            }
            self.log(&format!("tryon: «{}» ready ({} items, work {})", j.title, j.items.len(), j.work));
            self.tryon_state(&inst, &dxmod, &j)
        };
        self.tryon_emit(&st);
        if opts.pandora {
            return match self.build_try_on_pandora() {
                Ok(s) => Ok(s),
                Err(e) => {
                    self.log(&format!("tryon: Pandora build after the start failed: {e}"));
                    self.get_try_on()
                }
            };
        }
        Ok(st)
    }

    /// The steps of the start after the journal exists (§4.4 items 2–6).
    fn tryon_prepare(
        self: &Arc<Self>,
        j: &mut Journal,
        snap: &SetSnap,
        mut tried: Tried,
        opts: &TryOnOptions,
        save: Option<&Path>,
    ) -> AppResult<()> {
        let inst = snap.inst.clone();
        let dxmod = snap.dxmod.clone();
        let work = j.work();
        // 2. An archive: unpacked into `<work>\mods\<name>` with the installer.
        if let Some(archive) = tried.archive.clone() {
            let dest = work.join("mods");
            let (dir, fomod_choices) = match &tried.fomod {
                Some(sid) => {
                    let (dir, _, choices) = self.stage_fomod_mod(sid, &tried.name, &dest)?;
                    (dir, choices)
                }
                None => {
                    let _task = self.events.task(crate::install::TASK_INSTALL, "Примерочная: распаковка");
                    (self.stage_archive_mod(&archive, &tried.name, &dest)?, Vec::new())
                }
            };
            tried.name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(tried.name);
            tried.title = tried.name.clone();
            tried.files = doryx_insight::files::list_mod_files(&dir);
            tried.dir = Some(dir);
            let md = std::fs::metadata(&archive).ok();
            j.archive = Some(JArchive {
                path: archive.display().to_string(),
                size: md.as_ref().map_or(0, |m| m.len()),
                mtime_ms: md.and_then(|m| m.modified().ok()).map_or(0, super::ms_of),
                nexus: tried.nexus.as_ref().and_then(|n| n.mod_id),
                fomod: tried.fomod.is_some(),
                section: tried.section.as_ref().map(|s| s.section.clone()),
                section_exists: tried.section.as_ref().is_some_and(|s| s.exists),
                fomod_choices,
            });
            j.step = Some(JStep::Staged);
            if let Some(t) = j.items.iter_mut().find(|i| i.role == TryOnRole::Tried) {
                t.name = tried.name.clone();
                t.display_name = tried.name.clone();
            }
            j.title = title_of(&tried, &[]);
            self.tryon_save(&inst.dir, &dxmod, j)?;
            self.tryon_cut("staged")?;
            // The section from the unpacked files.
            let (reqs, section) = self
                .analyze_insight(&tried.files, &|rel: &str| doryx_insight::files::read_mod_file(tried.dir.as_deref().unwrap_or(&work), rel), &tried.name, tried.nexus)
                .unwrap_or_default();
            tried.requirements = reqs;
            if section.is_some() {
                tried.section = section;
            }
            if let Some(a) = j.archive.as_mut() {
                a.section = tried.section.as_ref().map(|s| s.section.clone());
                a.section_exists = tried.section.as_ref().is_some_and(|s| s.exists);
            }
        }
        // 3. The set on the active profile, with the real plugin headers.
        let c = self.tryon_compute(snap, &tried, Some(&opts.requirements), Some(&opts.instead))?;
        if let Some(b) = c.refusal() {
            return Err(AppError::new(b));
        }
        j.items = c.items.clone();
        j.staged_below = c.staged_below.clone();
        j.generators = c.generators.clone();
        j.title = title_of(&tried, &j.items);
        // 4. The try-on profile: built in a staging folder, the base lists kept, one rename.
        let real_dir = snap.profile.dir.clone();
        let my_games = snap.my_games.clone().unwrap_or_default();
        let staging = work.join("profile-staging");
        crate::hunt::build_test_profile(&real_dir, &my_games, &staging, save).map_err(|e| io_err("профиль примерки не создан", e))?;
        let base = work.join("base");
        std::fs::create_dir_all(&base).map_err(|e| io_err("папка base", e))?;
        for name in LISTS {
            if let Some(src) = crate::launch::find_file_ci(&real_dir, name) {
                let data = std::fs::read(&src).map_err(|e| io_err("список не прочитан", e))?;
                crate::timeline::store::write_durable(&base.join(name), &data).map_err(|e| io_err("список не сохранён", e))?;
            }
        }
        j.base_hashes = super::list_hashes(&real_dir);
        if let Some(old) = crate::hunt::clear_test_profile(&inst, &dxmod, TRY_ON_PROFILE).map_err(|e| io_err("старый профиль примерки не убран", e))? {
            self.log(&format!("tryon: an old try-on profile moved to {}", old.display()));
        }
        j.step = Some(JStep::ProfilePending);
        self.tryon_save(&inst.dir, &dxmod, j)?;
        self.tryon_cut("profile-pending")?;
        crate::timeline::store::durable_rename_dir(&staging, &inst.profile_dir(TRY_ON_PROFILE))
            .map_err(|e| io_err("профиль примерки не перенесён", e))?;
        j.profile_made = true;
        j.step = Some(JStep::Profile);
        self.tryon_save(&inst.dir, &dxmod, j)?;
        self.tryon_cut("profile")?;
        // The try-on lists: written into the try-on profile and kept as the run's lists.
        inst.write_modlist(TRY_ON_PROFILE, &c.placed.mods)?;
        inst.write_plugin_list(TRY_ON_PROFILE, &c.placed.plugins)?;
        let lists = work.join("lists");
        std::fs::create_dir_all(&lists).map_err(|e| io_err("папка lists", e))?;
        for name in LISTS {
            if let Some(src) = crate::launch::find_file_ci(&inst.profile_dir(TRY_ON_PROFILE), name) {
                let data = std::fs::read(&src).map_err(|e| io_err("список не прочитан", e))?;
                crate::timeline::store::write_durable(&lists.join(name), &data).map_err(|e| io_err("список не сохранён", e))?;
            }
        }
        // 5. The Overwrite copy.
        {
            let task = self.events.task("tryon-overwrite", "Примерочная: копия Overwrite");
            let t = std::time::Instant::now();
            let seed = overwrite::copy(&inst.paths.overwrite, &work.join(overwrite::COPY), &|done, total| {
                task.progress(
                    Some(if total == 0 { 1.0 } else { done as f64 / total as f64 }),
                    Some(format!("{} из {} МБ", done / 1_000_000, total.div_ceil(1_000_000))),
                );
            })
            .map_err(|e| io_err("копия Overwrite не сделана", e))?;
            overwrite::save_seed(&work, &seed).map_err(|e| io_err("список копии Overwrite не записан", e))?;
            self.log(&format!(
                "tryon: Overwrite copied ({} files, {} bytes) in {:?}",
                seed.files.len(),
                seed.bytes,
                t.elapsed()
            ));
        }
        j.step = Some(JStep::Overwrite);
        self.tryon_save(&inst.dir, &dxmod, j)?;
        self.tryon_cut("overwrite")?;
        // The learned in-place writes are seeded once (best effort).
        let mods: Vec<(String, PathBuf)> = c
            .placed
            .mods
            .iter()
            .filter(|m| m.enabled && m.kind == ModKind::Regular)
            .filter_map(|m| Some((m.name.clone(), m.path.clone()?)))
            .collect();
        let seeded = writes::seed(&dxmod, &mods);
        if seeded > 0 {
            self.log(&format!("tryon: game-writes.json seeded with {seeded} files"));
        }
        // 6. Ready (the commit point).
        j.phase = JPhase::Ready;
        j.step = Some(JStep::Committed);
        j.message = phase_message(j);
        self.tryon_save(&inst.dir, &dxmod, j)?;
        Ok(())
    }

    /// Removes what a preparing try-on made: its work folder and its try-on profile (the real
    /// profile was only read), then the journal.
    fn tryon_cleanup_preparing(&self, inst: &Instance, dxmod: &Path, j: &Journal) {
        if let Err(e) = self.tryon_remove_work(inst, dxmod, j) {
            self.log(&format!("tryon: work folder {} not removed: {e}", j.work));
        }
        let made = j.profile_made || j.step.is_some_and(|s| s >= JStep::ProfilePending);
        let p = inst.profile_dir(TRY_ON_PROFILE);
        if made
            && p.is_dir()
            && let Err(e) = std::fs::remove_dir_all(&p)
        {
            self.log(&format!("tryon: {} not removed: {e}", p.display()));
        }
        let _ = std::fs::remove_file(super::journal_path(dxmod));
    }

    // -------------------------------------------------------------------------- launch

    /// `tryOnLaunch`: writes the try-on lists and launches the primary game executable with the
    /// try-on profile (§4.5).
    pub fn try_on_launch(self: &Arc<Self>) -> AppResult<()> {
        self.wait_ready();
        let (inst, dxmod) = self.tryon_where()?;
        let (title, session, id, jtitle, work, swap) = {
            let _op = lock(&self.tryon.op);
            if self.tryon.launching.load(Ordering::SeqCst) {
                return Err(AppError::new("Примерка уже запускается."));
            }
            // Another DXMod window on this build may be keeping or discarding this try-on: its
            // lock (held until the game is started), then the journal as it is on disk.
            let _fl = file_lock(&dxmod)?;
            let Some(mut j) = self.tryon_reload(&inst.dir, &dxmod).filter(|j| j.phase != JPhase::Done) else {
                return Err(AppError::new("Примерка не идёт."));
            };
            match j.phase {
                JPhase::Ready | JPhase::Deciding | JPhase::Running => {}
                JPhase::Preparing => return Err(AppError::new("Примерка ещё готовится.")),
                _ => return Err(AppError::new("Примерка уже оставляется или выбрасывается.")),
            }
            self.tryon_refusals(&inst)?;
            // The previous run first: settled and its in-place changes put back.
            let failed = self.tryon_close_run(&mut j, &dxmod);
            self.tryon_save(&inst.dir, &dxmod, &j)?;
            if let Some(r) = failed {
                self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
                return Err(AppError::new(crate::hunt::guard::blocked_text(&r)));
            }
            let tried = j.tried().cloned().ok_or_else(|| AppError::new("Примерка повреждена: нет примеряемого мода."))?;
            if tried.staged {
                if !j.staged_dir().is_some_and(|d| d.is_dir()) {
                    return Err(AppError::new("Распакованный мод примерки пропал — примерку можно только выбросить."));
                }
            } else {
                if !inst.paths.mods.join(&tried.name).is_dir() {
                    return Err(AppError::new(format!(
                        "Мод «{}» пропал из папки модов — примерку можно только выбросить.",
                        tried.display_name
                    )));
                }
                let on = self
                    .with_session(|s| {
                        Ok(eq_fold(&s.profile.name, &j.real_profile)
                            && s.profile.mods.iter().any(|m| eq_fold(&m.name, &tried.name) && m.enabled))
                    })
                    .unwrap_or(false);
                if on {
                    return Err(AppError::new(format!(
                        "Этот мод уже включён в «{}» — примерять нечего. Примерку можно только выбросить.",
                        j.real_profile
                    )));
                }
            }
            let pdir = inst.profile_dir(TRY_ON_PROFILE);
            if !pdir.is_dir() {
                return Err(AppError::new("Профиль примерки пропал. Выбросьте примерку и начните заново."));
            }
            // The run's lists.
            for name in LISTS {
                if let Ok(data) = std::fs::read(j.work().join("lists").join(name)) {
                    doryx_core::fsutil::atomic_write(&pdir.join(name), &data)?;
                }
            }
            let ts = self.tryon_session(&inst, &j)?;
            // The guard: configs of the set's mods, the learned writes, My Games configs.
            let mods: Vec<(String, PathBuf)> = ts
                .profile
                .enabled_mod_folders()
                .filter_map(|m| Some((m.name.clone(), m.path.clone()?)))
                .collect();
            let paths: Vec<PathBuf> = mods.iter().map(|m| m.1.clone()).collect();
            let mut watched = crate::hunt::guard::watched_mods(&paths);
            let mut always: Vec<PathBuf> = writes::watched_files(&dxmod, &mods);
            if let Ok(u) = ts.user_dirs(self.user_dirs.as_ref()) {
                always.extend(crate::hunt::guard::watched_folder(&u.my_games.join("OStim"), true));
                always.extend(crate::hunt::guard::watched_folder(&u.my_games.join("JCUser"), false));
            }
            let always_set: HashSet<String> = always.iter().map(|p| p.display().to_string().to_lowercase()).collect();
            watched.extend(always);
            let n = j.runs.len() as u32 + 1;
            crate::hunt::guard::prepare_with(&guard_dir(&dxmod), &watched, &always_set, n, Some("run"))
                .map_err(|e| io_err("резервные копии настроек не сделаны", e))?;
            let exes: Vec<&doryx_core::Executable> = inst.executables.iter().filter(|e| !e.hide).collect();
            let title = crate::launch::primary_index(&exes)
                .map(|i| exes[i].title.clone())
                .ok_or_else(|| AppError::new("В списке программ MO2 нет игры."))?;
            let crash_dir = crate::crashes::crash_logs_dir(&ts.user_dirs(self.user_dirs.as_ref())?.my_games);
            let before = crate::crashes::crash_log_times(&crash_dir)
                .into_iter()
                .map(|(n, t)| (n, super::ms_of(t)))
                .collect();
            j.runs.push(JRun {
                n,
                started_ms: now_ms(),
                ended_ms: None,
                crash_dir: crash_dir.display().to_string(),
                before,
                cutoff_ms: None,
                event_id: None,
                outcome: None,
                crash_log: None,
                game_ms: None,
                note: None,
            });
            j.phase = JPhase::Running;
            j.recovery = None;
            j.message = format!("Примерка «{}»: игра запускается. Сохраняться можно: сейвы останутся в примерочной.", j.title);
            // Durable before the game starts: a power cut during the game is settled on open.
            self.tryon_save(&inst.dir, &dxmod, &j)?;
            self.tryon.launching.store(true, Ordering::SeqCst);
            let swap: Vec<(PathBuf, PathBuf)> = match &j.pandora {
                Some(p) if p.built => {
                    let to = j.work().join("pandora");
                    match &p.output_mod {
                        Some(m) => vec![(inst.paths.mods.join(m), to)],
                        None => vec![(j.work().join("--no-real-output--"), to)],
                    }
                }
                _ => Vec::new(),
            };
            (title, ts, j.id.clone(), j.title.clone(), j.work(), swap)
        };
        self.tryon_emit(&self.get_try_on().unwrap_or_else(|_| idle_state(None)));
        let r = self.launch_test(
            &title,
            crate::launch::TestLaunch {
                session,
                kind: crate::launch::TestKind::TryOn { id: id.clone(), title: jtitle },
                overwrite: crate::launch::TestOverwrite::Replace(work.join(overwrite::COPY)),
                hide: Vec::new(),
                swap,
            },
        );
        self.tryon.launching.store(false, Ordering::SeqCst);
        let _op = lock(&self.tryon.op);
        if r.is_err() {
            // The game never started: the run is dropped, the backups need no restore. Without
            // the lock (another window holds it) the run stays open and is settled later as a
            // run whose end DXMod did not see.
            if let Ok(_fl) = super::file_lock_wait(&dxmod, LOCK_WAIT)
                && let Some(mut j) = self.tryon_reload(&inst.dir, &dxmod).filter(|j| j.id == id)
                && j.open_run().is_some()
            {
                j.runs.pop();
                j.phase = if j.runs.is_empty() { JPhase::Ready } else { JPhase::Deciding };
                j.message = phase_message(&j);
                let _ = crate::hunt::guard::restore(&guard_dir(&dxmod), &j.work().join("changed"));
                self.tryon_save(&inst.dir, &dxmod, &j)?;
            }
        }
        if let Some(j) = self.tryon_load(&inst.dir, &dxmod).filter(|j| j.id == id) {
            self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
        }
        r
    }

    /// After a try-on game exited (Root cleared, before `exited` is announced): the run is
    /// closed — what DXMod saw (crash log, exit code, run time, Steam), the guard's restore, the
    /// in-place writes nothing put back (reported and learned), `deciding`.
    ///
    /// The caller wraps this in `catch_unwind`, which does nothing in the release build
    /// (`panic = "abort"`): a panic here ends DXMod. The journal covers it — the run was saved
    /// open (`endedMs` null) and the guard's restore is `pending` before the game started, so the
    /// next open settles the run and puts the files back ([`Core::tryon_recover_instance`]).
    pub(crate) fn tryon_after_launch(&self, end: &super::RunEnd) {
        let Ok((inst, dxmod)) = self.tryon_where() else {
            return;
        };
        let _op = lock(&self.tryon.op);
        // Another DXMod window on this build: its lock, then the journal from disk. Without it
        // the run stays open and is settled later (as a run whose end DXMod did not see).
        let Ok(_fl) = super::file_lock_wait(&dxmod, LOCK_WAIT) else {
            self.log("tryon: run end not recorded now: another DXMod holds the try-on lock");
            return;
        };
        let Some(mut j) = self.tryon_reload(&inst.dir, &dxmod).filter(|j| j.id == end.id) else {
            return;
        };
        let Some(run) = j.runs.last().cloned().filter(|r| r.ended_ms.is_none()) else {
            return;
        };
        let now = now_ms();
        let crash = crate::crashes::newest_new_crash_log(&end.crash_dir, &end.crash_before)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        use crate::api::GameOutcome;
        let outcome = match (end.outcome, &crash) {
            (Some(GameOutcome::Crash), _) | (_, Some(_)) => RunOutcome::Crash,
            (Some(GameOutcome::Ok), None) => RunOutcome::Ok,
            _ => RunOutcome::Unknown,
        };
        let ran = end.exit.game_ms.unwrap_or_else(|| (now - run.started_ms).max(0) as u64);
        let mut notes: Vec<String> = Vec::new();
        if outcome != RunOutcome::Crash && crate::timeline::steam_fail(&end.exit, ran).is_some() {
            notes.push("Игра не запустилась из-за Steam — запуск не считается.".into());
        } else if !end.exit.game_seen {
            notes.push("Игра не запустилась (SkyrimSE.exe не появился).".into());
        }
        if !end.root_changed.is_empty() {
            let list: Vec<String> = end.root_changed.iter().map(|p| p.display().to_string()).collect();
            notes.push(format!(
                "Игра изменила файлы в папке игры, которые DXMod вернуть не может (это не файлы настроек): {}. Их изменённые \
                 версии — в {}.",
                crate::hunt::guard::names(&list),
                j.work().join(overwrite::COPY).join("Root").display()
            ));
        }
        // In-place changes of the run are put back (see the guard).
        let report = crate::hunt::guard::restore(&guard_dir(&dxmod), &j.work().join("changed"));
        if !report.restored.is_empty() || !report.failed.is_empty() || !report.no_backup.is_empty() {
            self.log(&format!(
                "tryon run {}: guard restored {:?}, failed {:?}, no backup {:?}",
                run.n, report.restored, report.failed, report.no_backup
            ));
        }
        // What the game rewrote in the set's mods: learned; what nothing put back is said.
        let mods: Vec<(String, PathBuf)> = self
            .tryon_session(&inst, &j)
            .map(|ts| ts.profile.enabled_mod_folders().filter_map(|m| Some((m.name.clone(), m.path.clone()?))).collect())
            .unwrap_or_default();
        let since = SystemTime::UNIX_EPOCH + Duration::from_millis(run.started_ms.max(0) as u64);
        let watched: Vec<crate::tools::guard::Watched> = mods
            .iter()
            .map(|(n, d)| crate::tools::guard::Watched { name: n.clone(), dir: d.clone() })
            .collect();
        let hits = crate::tools::guard::changed_since(&watched, since);
        let handled: HashSet<String> = report
            .restored
            .iter()
            .chain(&report.failed)
            .chain(&report.no_backup)
            .map(|p| p.to_lowercase())
            .collect();
        let dirs: HashMap<&str, &PathBuf> = mods.iter().map(|(n, d)| (n.as_str(), d)).collect();
        let unguarded: Vec<String> = hits
            .iter()
            .filter_map(|h| dirs.get(h.name.as_str()).map(|d| d.join(&h.rel).display().to_string()))
            .filter(|p| !handled.contains(&p.to_lowercase()))
            .collect();
        let pairs: Vec<(String, String)> = hits.iter().map(|h| (h.name.clone(), h.rel.clone())).collect();
        let learned = writes::add(&dxmod, &pairs, "run", false);
        if learned > 0 {
            self.log(&format!("tryon run {}: {learned} in-place writes of the game learned", run.n));
        }
        let gnotes = guard_notes(&report, &unguarded);
        for n in gnotes {
            if !j.guard_notes.contains(&n) {
                j.guard_notes.push(n);
            }
        }
        if let Some(last) = j.runs.last_mut() {
            last.ended_ms = Some(now);
            last.outcome = Some(outcome);
            last.crash_log = crash;
            last.event_id = end.event_id.clone();
            last.game_ms = end.exit.game_ms;
            last.note = (!notes.is_empty()).then(|| notes.join(" "));
        }
        j.phase = JPhase::Deciding;
        j.message = phase_message(&j);
        // A new crash is mapped against the try-on set with a fresh view.
        *lock(&self.tryon.view) = None;
        if let Err(e) = self.tryon_save(&inst.dir, &dxmod, &j) {
            self.log(&format!("tryon: run {} not saved: {e}", run.n));
        }
        self.log(&format!("tryon run {}: {outcome:?}, crash log {:?}", run.n, j.runs.last().and_then(|r| r.crash_log.clone())));
        self.tryon_emit(&self.tryon_state(&inst, &dxmod, &j));
    }

    // ------------------------------------------------------------------------ recovery

    /// At open (§8): an interrupted try-on is settled — a preparing one removed, a running one
    /// settled from the crash logs with its restore, a keep before its point of no return back
    /// to «решите», a keep after it and a discard finished forward. Never fails: a keep that
    /// cannot be finished holds writes and launches until it can.
    ///
    /// First a Root deploy a crash left in the game folder is cleared (its changes go into the
    /// run's Overwrite copy), so a keep or a discard finished here never deletes the copy before
    /// the Root sync has put the run's files into it. Then Pandora's `Settings.json` that a
    /// crashed try-on build left pointing at the try-on output is put back.
    pub(crate) fn tryon_recover_instance(self: &Arc<Self>) {
        let Ok((inst, dxmod)) = self.tryon_where() else {
            return;
        };
        if !super::journal_path(&dxmod).is_file() {
            *lock(&self.tryon.cache) = None;
            *lock(&self.tryon.hold) = None;
            return;
        }
        self.recover_root_on_startup();
        // The same order as every try-on step: the in-process lock, then the file lock.
        let _op = lock(&self.tryon.op);
        let Ok(_fl) = file_lock(&dxmod) else {
            self.log("tryon: recovery skipped: another DXMod holds the try-on lock");
            return;
        };
        // Another window may have finished or changed it meanwhile: the journal from disk.
        let Some(mut j) = self.tryon_reload(&inst.dir, &dxmod) else {
            *lock(&self.tryon.hold) = None;
            return;
        };
        self.tryon.recovering.store(true, Ordering::SeqCst);
        // Not while a try-on Pandora build of this or another window is live; a mark it left is
        // dropped.
        if !self.tryon_pandora_building(&j) {
            let mark = j.pandora_building.take().is_some();
            if self.tryon_pandora_settings_back(&mut j) | mark {
                let _ = self.tryon_save(&inst.dir, &dxmod, &j);
            }
        }
        let done = match j.phase {
            JPhase::Preparing => {
                self.tryon_cleanup_preparing(&inst, &dxmod, &j);
                let item = j.history_item(Decision::Interrupted, None);
                let mut h = j.clone();
                h.recovery = Some("Подготовка примерки прервалась — ничего не изменено. Начните примерку снова.".into());
                self.tryon_finish(&inst.dir, &dxmod, &h, item);
                *lock(&self.tryon.last) = h.recovery.clone().map(LastTryOn::Recovered);
                self.log(&format!("tryon: interrupted preparation of «{}» removed", j.title));
                true
            }
            JPhase::Running => {
                if self.tryon_settle(&mut j, &dxmod, true) {
                    let _ = self.tryon_save(&inst.dir, &dxmod, &j);
                }
                false
            }
            JPhase::Keeping => {
                if super::keep_past(&mut j, &inst) {
                    // A placement that keeps ending DXMod (a panic aborts the release build) is
                    // finished without the sort engines (`keepAttempts`, counted by the keep).
                    j.recovery = Some(if let Some(u) = &j.update {
                        format!("Оставление обновления прервалось: новая версия «{}» уже на месте, DXMod доводит его до конца.", u.name)
                    } else if j.tried().is_some_and(|t| t.staged) {
                        "Оставление прервалось: мод уже в папке модов, DXMod доводит его до конца.".into()
                    } else {
                        "Оставление прервалось: списки профиля уже записаны, DXMod доводит его до конца.".into()
                    });
                    let _ = self.tryon_save(&inst.dir, &dxmod, &j);
                    // The hold is this very keep's: it must not refuse its own list write.
                    *lock(&self.tryon.hold) = None;
                    match self.tryon_keep_forward(&mut j, &inst, &dxmod) {
                        Ok(r) => {
                            *lock(&self.tryon.hold) = None;
                            *lock(&self.tryon.last) =
                                Some(LastTryOn::Recovered(format!("{} {}", j.recovery.clone().unwrap_or_default(), r.message)));
                            true
                        }
                        Err(e) => {
                            let msg = format!(
                                "Оставление «{}» прервалось и ещё не доведено до конца: {e} Закройте MO2 и программы, которые \
                                 держат файлы, и откройте сборку снова.",
                                j.title
                            );
                            self.log(&format!("tryon: keep recovery failed: {e}"));
                            *lock(&self.tryon.hold) = Some(msg);
                            false
                        }
                    }
                } else {
                    j.keep = None;
                    j.phase = JPhase::Deciding;
                    j.message = phase_message(&j);
                    j.recovery = Some(match (&j.update, j.update_lost) {
                        (Some(u), Some(_)) => format!(
                            "Оставление обновления прервалось во время замены: папки «{}» нет, прежняя версия в dxmod\\replaced. \
                             Нажмите «Оставить обновление» ещё раз — новая версия встанет вместо неё; если сборку открывали заново, \
                             проверьте место мода в списке.",
                            u.name
                        ),
                        _ => "Оставление прервалось до изменений — решите снова.".into(),
                    });
                    let _ = self.tryon_save(&inst.dir, &dxmod, &j);
                    *lock(&self.tryon.hold) = None;
                    false
                }
            }
            JPhase::Discarding => match self.tryon_discard_forward(&mut j, &inst, &dxmod) {
                Ok(r) => {
                    *lock(&self.tryon.last) =
                        Some(LastTryOn::Recovered(format!("Выбрасывание примерки прервалось и доведено до конца. {}", r.message)));
                    true
                }
                Err(e) => {
                    self.log(&format!("tryon: discard recovery failed: {e}"));
                    false
                }
            },
            JPhase::Ready | JPhase::Deciding | JPhase::Done => false,
        };
        self.tryon.recovering.store(false, Ordering::SeqCst);
        let st = if done {
            idle_state(lock(&self.tryon.last).clone())
        } else {
            match self.tryon_load(&inst.dir, &dxmod) {
                Some(j) => self.tryon_state(&inst, &dxmod, &j),
                None => idle_state(lock(&self.tryon.last).clone()),
            }
        };
        self.tryon_emit(&st);
    }

    /// A Root deploy a crash left in the game folder is cleared now (an isolated try-on deploy
    /// syncs its changes into the run's Overwrite copy). Keep and discard refuse to archive or
    /// delete the copy while one is still there (the game or a program may still use it).
    pub(crate) fn tryon_root_settled(self: &Arc<Self>, inst: &Instance) -> AppResult<()> {
        if crate::recovery::stale_deployers(&self.paths.data_dir, inst).is_empty() {
            return Ok(());
        }
        self.recover_root_on_startup();
        if crate::recovery::stale_deployers(&self.paths.data_dir, inst).is_empty() {
            return Ok(());
        }
        Err(AppError::new(
            "Файлы Root прошлого запуска ещё в папке игры (игра или программа ещё работает?). Закройте её — DXMod уберёт их, \
             перенесёт изменения в копию Overwrite примерки и тогда закончит.",
        ))
    }

    /// The active real output of Pandora (mod name) and its patch selection (active codes).
    pub(crate) fn tryon_pandora_selection(&self) -> (Option<String>, HashSet<String>) {
        let out = self
            .tools_detected(false)
            .ok()
            .and_then(|d| d.iter().find(|x| x.id == "pandora").and_then(|x| x.output_mod.clone()));
        let codes = out
            .as_ref()
            .and_then(|m| self.with_session(|s| Ok(s.instance.paths.mods.join(m))).ok())
            .and_then(|dir| {
                std::fs::read_to_string(
                    dir.join(crate::tools::pandora::ENGINE_DIR).join(crate::tools::pandora::ACTIVE_MODS),
                )
                .ok()
            })
            .and_then(|t| doryx_insight::regen::parse_active_mods(&t))
            .map(|v| v.into_iter().filter(|e| e.active).map(|e| e.code).collect())
            .unwrap_or_default();
        (out, codes)
    }

    /// Why the try-on Pandora build cannot run (`None`: it can).
    pub(crate) fn tryon_pandora_blocked(&self, has_output: bool) -> Option<String> {
        let found = self
            .tools_detected(false)
            .ok()
            .is_some_and(|d| d.iter().any(|x| x.id == "pandora" && x.exe.is_some()));
        if !found {
            return Some("Pandora не найдена в сборке.".into());
        }
        if !has_output {
            return Some(
                "В этом профиле нет мода вывода Pandora с выбором патчей: выберите его на экране «Инструменты».".into(),
            );
        }
        None
    }
}

/// Adds a suggestion unless the mod is suggested already.
fn push_suggestion(v: &mut Vec<TryOnSuggestion>, s: TryOnSuggestion) {
    if !v.iter().any(|x| x.mod_id == s.mod_id) {
        v.push(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_stems_tell_aspect_ratio_variants_apart() {
        assert_eq!(variant_stem("Vel'dun UI 21X9"), ("vel'dun ui".to_string(), Some("21x9".to_string())));
        assert_eq!(variant_stem("Vel'dun UI 16X9").0, variant_stem("Vel'dun UI 21X9").0);
        assert_eq!(variant_stem("Well Cock'd Patches (32X9)").1.as_deref(), Some("32x9"));
        assert_eq!(variant_stem("ENB - AMON REBORN"), ("enb amon reborn".to_string(), None));
        assert_ne!(variant_stem("Vel'dun Overhauls 21X9").0, variant_stem("Vel'dun UI 21X9").0);
        assert!(has_root_dll(&[("Root/d3d11.dll".into(), 1)], "d3d11.dll"));
        assert!(has_root_dll(&[(r"ROOT\D3D11.dll".into(), 1)], "d3d11.dll"));
        assert!(!has_root_dll(&[("d3d11.dll".into(), 1)], "d3d11.dll"));
    }

    /// `tryon.json` round-trips with every field, and an older file without the optional ones
    /// still reads.
    #[test]
    fn the_journal_round_trips() {
        let j = Journal {
            version: 1,
            id: "2026-11-18_15-02-11".into(),
            instance: r"D:\I".into(),
            real_profile: "V5.4 NO-LORE".into(),
            profile: TRY_ON_PROFILE.into(),
            title: "БЕСКОНЕЧНАЯ СТАМИНА".into(),
            phase: JPhase::Keeping,
            step: Some(JStep::Committed),
            source: TryOnSource::Archive { archive: r"D:\I\downloads\a.7z".into(), fomod_session: None },
            items: vec![JItem {
                role: TryOnRole::Tried,
                name: "A".into(),
                display_name: "A".into(),
                staged: true,
                placement: "x".into(),
                plugins: vec![TryOnPlugin { name: "A.esp".into(), light: true, load_index: Some("FE:000".into()), after: None }],
                has_root: false,
                size_bytes: 3,
            }],
            work: r"D:\I\dxmod\tryon\2026-11-18_15-02-11".into(),
            staged_below: Some("B".into()),
            archive: Some(JArchive { path: "a".into(), size: 1, mtime_ms: 2, nexus: Some(3), fomod: false, section: None, section_exists: false, fomod_choices: Vec::new() }),
            save: Some("Save42.ess".into()),
            base_hashes: vec![("modlist.txt".into(), Some("ab".into())), ("lockedorder.txt".into(), None)],
            profile_made: true,
            pandora: Some(JPandora { built: true, at: "t".into(), codes: vec!["x".into()], output_mod: Some("O".into()), message: None }),
            pandora_settings: Some(JPandoraSettings { file: "s".into(), backup: None, written: 7 }),
            pandora_building: Some(JPandoraBuilding { pid: 4, core: 1, started_ms: 9 }),
            generators: Vec::new(),
            runs: vec![JRun {
                n: 1,
                started_ms: 5,
                ended_ms: Some(6),
                crash_dir: "c".into(),
                before: vec![("crash-1.log".into(), 4)],
                cutoff_ms: None,
                event_id: Some("ev".into()),
                outcome: Some(RunOutcome::Ok),
                crash_log: None,
                game_ms: Some(1),
                note: None,
            }],
            guard_notes: vec!["n".into()],
            keep: Some(JKeep { moved: true, saves: vec![JSaveCopy { from: "s".into(), target: Some("t".into()), done: false, note: None }], ..JKeep::default() }),
            keep_attempts: 2,
            discard: None,
            message: "m".into(),
            started_ms: 1,
            recovery: None,
            update: None,
            update_folder_ms: None,
            update_folder_print: None,
            update_lost: None,
        };
        let text = serde_json::to_string(&j).unwrap();
        assert!(text.contains("\"phase\":\"keeping\"") && text.contains("\"step\":\"committed\"") && text.contains("\"stagedBelow\":\"B\""), "{text}");
        assert_eq!(serde_json::from_str::<Journal>(&text).unwrap(), j);
        let old = r#"{"version":1,"id":"x","instance":"i","realProfile":"p","profile":"t","title":"T","phase":"ready","source":{"kind":"mod","modId":3},"items":[],"work":"w","message":"","startedMs":0}"#;
        let o: Journal = serde_json::from_str(old).unwrap();
        assert_eq!((o.phase, o.source), (JPhase::Ready, TryOnSource::Mod { mod_id: 3 }));
    }
}
