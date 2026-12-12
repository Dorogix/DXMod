//! «Помощник установки» (design note `docs\notes\install-helper-design.md`): hints for one
//! archive (and an optional FOMOD session) judged against the active profile BEFORE the files
//! land, FOMOD option badges, the mod card after an install, and the helper's settings.
//!
//! - [`facts`]: the build side, cached per list generation (same-mod evidence, the README
//!   matcher's mods, learned sections / prefixes, the game's scripts, ESL candidates);
//! - [`hints`]: the hints themselves (pure computation) and the FOMOD option hints;
//! - [`cards`]: `<instance>\dxmod\mod-cards\<folded mod name>.json`;
//! - [`fetch`]: «Докачать недостающее» (`planFetchMissing`, read-only) and the Nexus look-ups
//!   it shares with the stage-B `nexus` hint (API v2 requirements, files lists; in-memory
//!   caches).
//!
//! `getInstallHints` answers at once with the fast hints (layout, requirements, slots, same mod,
//! name / section / version, file conflicts) and — when reading is cheap (zip, non-solid 7z, an
//! extracted FOMOD session, or ≤ 64 MiB unpacked) — also with the README / plugin / script /
//! DLL hints. For a solid 7z or RAR bigger than that the answer says `pending: true` and a
//! background task reads them within 1.5 s (then the read is stopped) and sends the full hints
//! by the `install-hints` event (`pending: false`); a newer request or an install cancels it.
//! The Nexus requirements of an archive from Nexus come the same way when not cached. When the
//! background task cannot start, the answer is final (`pending: false`) with a note. Reading a
//! FOMOD session's archive happens outside the sessions lock. Nothing here writes, except the
//! mod card after a successful install. `installMod` never waits for hints.

pub mod autotick;
pub mod cards;
pub mod facts;
pub mod fetch;
pub mod hints;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doryx_core::plugins::LightCache;
use doryx_core::text::fold_case;
use doryx_insight::readme::Doc;
use doryx_insight::skse;
use doryx_install::archive::{self as arc, ArchiveSource, DownloadMeta, Layout};
use doryx_install::fomod::{ModuleInfo, OptionHint, StepView};
use doryx_install::plan::InstallPlan;
use doryx_install::source::{DirSource, ModSource, norm};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::install::{FomodSession, SessionSource, analyze_source, cheap_contents, nexus_of};
use crate::state::{Core, lock};
pub use cards::ModCard;
use hints::{Contents, Ctx, Input, OptionEnv, Planned};

/// The event with the slow hints of an archive (must match `app/src/api/tauri.ts`).
pub const EV_INSTALL_HINTS: &str = "install-hints";
/// Archives that are not random access are read inline up to this unpacked size.
pub const SLOW_BYTES: u64 = 64 << 20;
/// Time the background read may take before the hints are sent without it.
pub const BUDGET: Duration = Duration::from_millis(1500);

// ------------------------------------------------------------------------- contract types

/// `HintSeverity` (sort order: critical first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    Warning,
    Tip,
    Info,
}

/// `HintStep` (the panel order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Needs,
    Choose,
    Place,
    Overrides,
    Rebuild,
    After,
}

/// `HintAction`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum HintAction {
    SetName { name: String },
    SetSection { section: String },
    SetVersion { version: String },
    Replace { existing: String },
    TryOn,
    OpenReadme { doc: String, line: usize },
    OpenUrl { url: String },
    Regen { tool: &'static str },
}

/// `InstallHint`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallHint {
    pub id: String,
    pub kind: &'static str,
    pub severity: Severity,
    pub step: Step,
    pub title: String,
    pub text: String,
    pub evidence: Vec<String>,
    pub action: Option<HintAction>,
    pub always_shown: bool,
}

/// `InstallHints.suggestions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestions {
    pub name: Option<String>,
    pub section: Option<String>,
    pub version: Option<String>,
    pub existing_mod: Option<String>,
    pub mode: Option<&'static str>,
}

/// One of `InstallSlots.eslCandidates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EslCandidate {
    pub plugin: String,
    pub how: &'static str,
}

/// `InstallSlots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSlots {
    pub full_before: usize,
    pub full_after: usize,
    pub max_full: usize,
    pub light_after: usize,
    pub max_light: usize,
    pub new_full: Vec<String>,
    pub new_light: Vec<String>,
    /// Plugins whose ESL flag was not read yet and that the build does not have: counted in
    /// neither number (never a false «over the limit»); a `slots` warning says so.
    pub unknown_flag: Vec<String>,
    pub esl_candidates: Vec<EslCandidate>,
}

/// `InstallHints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallHints {
    pub archive: String,
    pub session: Option<String>,
    pub pending: bool,
    pub hints: Vec<InstallHint>,
    pub suggestions: Suggestions,
    pub slots: InstallSlots,
    pub language: Option<&'static str>,
    pub readme: Vec<Doc>,
    pub summary: String,
}

/// `InstallHelperSettings.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HelperMode {
    #[default]
    Beginner,
    Experienced,
}

/// `InstallHelperSettings`: global (not per build), in DXMod's `settings.json` as
/// `installHelper`. Critical hints are always shown (owner's decision 19.11.2026).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InstallHelperSettings {
    pub mode: HelperMode,
    /// Stage B (Nexus requirements); the owner agreed, default on.
    pub nexus_lookups: bool,
}

impl Default for InstallHelperSettings {
    fn default() -> Self {
        InstallHelperSettings { mode: HelperMode::Beginner, nexus_lookups: true }
    }
}

// --------------------------------------------------------------------------------- runtime

/// Test hooks of the background path.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct HelperHooks {
    /// Read every archive in the background (as a big solid one).
    pub force_background: bool,
    /// The background task waits this long before reading (cancel tests).
    pub background_delay_ms: u64,
    /// The README matcher also knows the frameworks that wait for the fact check.
    pub pending_frameworks: bool,
    /// No 24-byte header reads (as for a solid archive).
    pub no_head_reads: bool,
    /// The background task cannot start.
    pub fail_spawn: bool,
    /// `planFetchMissing` treats these requirement ids as missing (a real build that has them).
    pub pretend_missing: Vec<String>,
    /// A FOMOD session's hints wait this long after the session was looked at (lock tests).
    pub session_read_delay_ms: u64,
    /// A FOMOD session's archive is not cheap to read (as a solid 7z not extracted yet).
    pub fomod_not_cheap: bool,
    /// The background reader stalls this long (or until it is told to stop) before reading.
    pub reader_stall_ms: u64,
    /// The stalled reader was told to stop.
    pub reader_stopped: Arc<AtomicBool>,
}

/// State of the helper in the core.
#[derive(Default)]
pub(crate) struct HelperRuntime {
    pub(crate) facts: Mutex<Option<Arc<facts::BuildFacts>>>,
    pub(crate) folders: Mutex<HashMap<PathBuf, facts::FolderFacts>>,
    pub(crate) game_scripts: Mutex<Option<(PathBuf, Arc<HashSet<String>>)>>,
    pub(crate) light: Mutex<LightCache>,
    /// (session, list generation, candidates).
    pub(crate) esl: Mutex<Option<(u64, u64, facts::EslList)>>,
    /// Number of the latest request: a background task of an older one stops.
    pub(crate) request: AtomicU64,
    /// README documents of the last hints with contents: (folded archive path, documents),
    /// for the mod card of a README that is not installed with the mod.
    pub(crate) last_docs: Mutex<Option<(String, Vec<Doc>)>>,
    /// Background tasks running (tests wait for them).
    pub(crate) running: AtomicU64,
    /// Nexus answers (API v2 requirements, files lists) kept in memory.
    pub(crate) nexus: fetch::NexusCache,
    #[cfg(test)]
    pub(crate) hooks: Mutex<HelperHooks>,
}

/// A source the helper reads outside the FOMOD sessions lock.
#[derive(Clone)]
pub(crate) enum Shared {
    Archive(Arc<ArchiveSource>),
    Dir(Arc<DirSource>),
}

impl Shared {
    pub(crate) fn get(&self) -> &dyn ModSource {
        match self {
            Shared::Archive(a) => a.as_ref(),
            Shared::Dir(d) => d.as_ref(),
        }
    }
}

/// The fast facts of an archive (or a FOMOD session) and how to read it.
pub(crate) struct Prepared {
    pub input: Input,
    pub src: Shared,
    /// Reading the contents is cheap (random access, extracted, or ≤ 64 MiB unpacked).
    pub read_ok: bool,
}

/// What a FOMOD session gives the helper, taken under the sessions lock (no reading).
struct SessionSnap {
    archive: PathBuf,
    src: Shared,
    read_ok: bool,
    /// Single files can be read cheaply (header reads, option plugins).
    random: bool,
    plan: InstallPlan,
    module: ModuleInfo,
    /// The options chosen so far with their files.
    chosen: Vec<(String, InstallPlan)>,
}

/// SKSE's runtime of the session: game version, SKSE version, Address Library present.
fn runtime_of(game_version: Option<&str>, loader: Option<PathBuf>, address_library: bool) -> Option<skse::Runtime> {
    let game = skse::pack_text(game_version?)?;
    let skse_v = loader.and_then(|p| crate::runtime::file_version(&p)).and_then(|v| skse::pack_text(&v));
    Some(skse::Runtime { game, skse: skse_v, address_library })
}

impl Core {
    /// `getInstallHelperSettings`.
    pub fn get_install_helper_settings(&self) -> InstallHelperSettings {
        self.settings.read(|s| s.install_helper.clone())
    }

    /// `setInstallHelperSettings`: stores and returns the settings.
    pub fn set_install_helper_settings(&self, s: InstallHelperSettings) -> AppResult<InstallHelperSettings> {
        self.settings.update(|st| st.install_helper = s.clone())?;
        Ok(s)
    }

    /// Stops a background hints task (a newer request, an install).
    pub(crate) fn cancel_install_hints(&self) {
        self.helper.request.fetch_add(1, Ordering::SeqCst);
    }

    /// Waits until no background hints task runs (tests).
    pub fn wait_install_hints(&self, timeout: Duration) -> bool {
        let t = Instant::now();
        while self.helper.running.load(Ordering::SeqCst) > 0 {
            if t.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    /// The SKSE runtime of the session (for DLL verdicts).
    pub(crate) fn helper_runtime(&self) -> Option<skse::Runtime> {
        let (game_version, game_dir, roots, al) = self
            .with_session(|s| {
                let build = crate::insight::build_view(s, true);
                let al = matches!(build.address_library().0, doryx_insight::Presence::Enabled(_));
                let roots: Vec<PathBuf> = s
                    .profile
                    .mods
                    .iter()
                    .filter(|m| m.enabled && s.quick(&m.name).has_root)
                    .filter_map(|m| m.path.clone())
                    .collect();
                Ok((s.game_version.clone(), s.instance.game.path.clone(), roots, al))
            })
            .ok()?;
        let loader = std::iter::once(game_dir.join("skse64_loader.exe"))
            .chain(roots.iter().rev().map(|m| m.join("Root").join("skse64_loader.exe")))
            .find(|p| p.is_file());
        runtime_of(game_version.as_deref(), loader, al)
    }

    /// The build side of the hints.
    fn helper_ctx(&self, facts: Arc<facts::BuildFacts>) -> AppResult<Ctx> {
        type Snap = (
            doryx_insight::BuildView,
            HashMap<String, (bool, bool, String)>,
            usize,
            usize,
            Option<Arc<doryx_core::ConflictIndex>>,
            Vec<(String, bool)>,
            Option<String>,
            bool,
        );
        let (build, plugins, full_before, light_before, index, list, game_version, synthesis): Snap = self.with_session(|s| {
            Ok((
                crate::insight::build_view(s, true),
                s.plugins
                    .plugins
                    .iter()
                    .map(|p| (fold_case(&p.name).into_owned(), (p.active || p.force_loaded, p.is_light, p.origin_name.clone())))
                    .collect(),
                s.plugins.counts.active_full,
                s.plugins.counts.active_light,
                s.index.clone(),
                s.profile.mods.iter().map(|m| (m.name.clone(), m.is_separator)).collect(),
                s.game_version.clone(),
                s.plugins.find("Synthesis.esp").is_some_and(|p| p.active),
            ))
        })?;
        let tree = lock(&self.vdata.tree)
            .clone()
            .filter(|t| t.archives_ready && index.as_ref().is_some_and(|i| Arc::ptr_eq(i, &t.index)));
        #[cfg(test)]
        let pending = lock(&self.helper.hooks).pending_frameworks;
        #[cfg(not(test))]
        let pending = false;
        let frameworks = if pending {
            doryx_insight::data::frameworks_including_pending().to_vec()
        } else {
            doryx_insight::data::frameworks().to_vec()
        };
        Ok(Ctx {
            esl: self.helper_esl_candidates(false)?,
            facts,
            build,
            plugins,
            full_before,
            light_before,
            index,
            tree,
            list,
            game_version,
            frameworks,
            synthesis,
            nexus: None,
        })
    }

    /// Plugin states for the FOMOD option hints: folded name → (active, providing mod).
    fn plugin_states(&self) -> HashMap<String, (bool, Option<String>)> {
        self.with_session(|s| {
            Ok(s.plugins
                .plugins
                .iter()
                .map(|p| (fold_case(&p.name).into_owned(), (p.active || p.force_loaded, Some(p.origin_name.clone()).filter(|o| o != "Data"))))
                .collect())
        })
        .unwrap_or_default()
    }

    /// Fills `FomodOption.hints` and `FomodOption.pick` of a step, then `FomodStep.recommended`
    /// («Умные патчи» stage C, [`autotick`]). Never disables an option; a forced option (required,
    /// not usable, a «select all» group) gets no pick — it is not the user's choice.
    pub(crate) fn fomod_option_hints(&self, s: &FomodSession, step: &mut StepView) {
        let states = self.plugin_states();
        let (src, read_ok): (&dyn ModSource, bool) = match &s.source {
            SessionSource::Archive(a) => (a.as_ref(), a.random_access()),
            SessionSource::Extracted { src, .. } => (src.as_ref(), true),
        };
        #[cfg(test)]
        let read_ok = read_ok && !lock(&self.helper.hooks).fomod_not_cheap;
        let env = self.option_env(src, &states, read_ok);
        for g in &mut step.groups {
            for o in &mut g.options {
                if let Some(plan) = s.wizard.option_files(&o.id) {
                    let j = hints::judge_option(src, &plan, &env, &o.name);
                    o.hints = j.hints;
                    o.pick = j.pick.filter(|_| !o.disabled);
                }
            }
        }
        step.recommended = autotick::step_recommended(step);
    }

    fn option_env<'a>(&self, src: &dyn ModSource, states: &'a HashMap<String, (bool, Option<String>)>, read_ok: bool) -> OptionEnv<'a> {
        let own: HashSet<String> = src
            .files()
            .iter()
            .filter(|e| doryx_insight::plugin::is_plugin_name(&e.path))
            .map(|e| e.path.rsplit(['/', '\\']).next().unwrap_or(&e.path).to_lowercase())
            .collect();
        let game_version = self.with_session(|s| Ok(s.game_version.clone())).ok().flatten();
        OptionEnv {
            plugins: states,
            own_plugins: own,
            runtime: self.helper_runtime(),
            game_version,
            read_ok,
        }
    }

    /// `getInstallHints`: the hints of `archive` (with the choices of a FOMOD session when given).
    pub fn get_install_hints(&self, archive: &str, fomod_session: Option<&str>) -> AppResult<InstallHints> {
        self.wait_ready();
        let req = self.helper.request.fetch_add(1, Ordering::SeqCst) + 1;
        let t0 = Instant::now();
        let facts = self.helper_facts()?;
        let facts_ms = facts.build_ms;
        let runtime = self.helper_runtime();
        let Prepared { input, src, read_ok } = self.helper_input(archive, fomod_session, &facts)?;
        let inline = read_ok.then(|| hints::read_contents(src.get(), &input, runtime, &AtomicBool::new(false)));
        #[cfg(test)]
        let inline = if lock(&self.helper.hooks).force_background { None } else { inline };
        // Stage B: the requirements of the archive's Nexus page (cached, else in the background).
        let nexus_id = self.nexus_lookup_id(&input);
        let nexus_cached = nexus_id.and_then(|id| self.cached_nexus_requirements(id));
        let mut ctx = self.helper_ctx(facts)?;
        ctx.nexus = nexus_cached.clone();
        let mut out = hints::build(&input, inline.as_ref(), &ctx, false);
        if let Some(c) = &inline {
            self.remember_docs(&input.archive, &c.docs);
        }
        let need_esl = ctx.esl.is_none() && out.slots.full_after >= out.slots.max_full && !out.slots.new_full.is_empty();
        let need_nexus = nexus_id.filter(|_| nexus_cached.is_none());
        if inline.is_none() || need_esl || need_nexus.is_some() {
            if self.spawn_hints_task(req, input, inline, runtime, need_nexus) {
                out.pending = true;
            } else {
                // The answer is final: nothing will follow by the event.
                out.pending = false;
                out.hints.push(not_started_hint());
                out.hints.sort_by_key(|h| (h.step, h.severity));
            }
        }
        self.log(&format!(
            "install hints: {} in {:.0} ms (build facts {:.0} ms when built; {} hints, pending {})",
            out.archive,
            t0.elapsed().as_secs_f64() * 1000.0,
            facts_ms,
            out.hints.len(),
            out.pending
        ));
        Ok(out)
    }

    /// The fast facts of `archive` or of a FOMOD session, and the source to read it from. A
    /// session's archive is read outside the sessions lock (`fomodNext` / `fomodBack` never wait
    /// for the hints).
    pub(crate) fn helper_input(&self, archive: &str, fomod_session: Option<&str>, facts: &facts::BuildFacts) -> AppResult<Prepared> {
        match fomod_session.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => {
                let snap = {
                    let sessions = lock(&self.install.sessions);
                    let s = sessions.get(sid).ok_or_else(|| {
                        AppError::new("Сеанс установщика FOMOD не найден (он закрыт или устарел). Начните установку заново.")
                    })?;
                    let (src, read_ok, random) = match &s.source {
                        SessionSource::Archive(a) => (Shared::Archive(a.clone()), cheap_contents(a), a.random_access()),
                        SessionSource::Extracted { src, .. } => (Shared::Dir(src.clone()), true, true),
                    };
                    let chosen = s
                        .wizard
                        .chosen_options()
                        .into_iter()
                        .filter_map(|(id, n)| s.wizard.option_files(&id).map(|p| (n, p)))
                        .collect();
                    SessionSnap {
                        archive: s.archive.clone(),
                        src,
                        read_ok,
                        random,
                        plan: s.wizard.plan_so_far(&s.env).plan,
                        module: s.wizard.module(),
                        chosen,
                    }
                };
                #[cfg(test)]
                {
                    let delay = lock(&self.helper.hooks).session_read_delay_ms;
                    std::thread::sleep(Duration::from_millis(delay));
                }
                let states = self.plugin_states();
                let input = self.session_input(&snap, sid, facts, &states);
                Ok(Prepared { input, src: snap.src, read_ok: snap.read_ok })
            }
            None => {
                let path = PathBuf::from(archive.trim());
                if !path.is_file() {
                    return Err(AppError::new(format!("Архив не найден: {}", path.display())));
                }
                let src = ArchiveSource::open(&path).map_err(AppError::new)?;
                let cheap = cheap_contents(&src);
                let input = self.archive_input(&src, &path, cheap, facts);
                Ok(Prepared { input, src: Shared::Archive(Arc::new(src)), read_ok: cheap })
            }
        }
    }

    /// ESL flags from the plugin headers when single files are cheap to read (`random`); `partial`:
    /// the source reads just the header (a zip, a folder), else only plugins up to 4 MiB are read
    /// (as `layout.rs` does for the Skyrim LE check).
    fn head_flags(&self, src: &dyn ModSource, random: bool, partial: bool, plan: &[Planned]) -> HashMap<String, bool> {
        #[cfg(test)]
        if lock(&self.helper.hooks).no_head_reads {
            return HashMap::new();
        }
        if !random {
            return HashMap::new();
        }
        hints::plugin_flags(src, plan, if partial { u64::MAX } else { hints::HEAD_WHOLE_MAX })
    }

    /// The fast facts of an archive without a FOMOD session.
    fn archive_input(&self, src: &ArchiveSource, path: &Path, cheap: bool, facts: &facts::BuildFacts) -> Input {
        let download = DownloadMeta::read_for(path);
        let analysis = analyze_source(src, path, download.as_ref(), &facts.mods);
        let sizes: HashMap<String, u64> = src.files().iter().map(|e| (norm(&e.path), e.size)).collect();
        let (plan, requirements, section) = if analysis.layout == Layout::Fomod {
            (None, Vec::new(), None)
        } else {
            let plan = arc::simple_plan(src, &analysis);
            let (r, s) = self.analyze_plan(src, &plan, &analysis.suggested_name, nexus_of(download.as_ref()), cheap);
            let planned = plan
                .resolved()
                .into_iter()
                .map(|f| Planned { dest: f.dest.clone(), source: f.source.clone(), size: sizes.get(&norm(&f.source)).copied().unwrap_or(0) })
                .collect();
            (Some(planned), r, s)
        };
        let zip = src.format() == arc::Format::Zip;
        let plugin_flags = self.head_flags(src, src.random_access(), zip, plan.as_deref().unwrap_or(&[]));
        Input {
            archive: path.to_path_buf(),
            session: None,
            analysis,
            requirements,
            section,
            plan,
            files: src.files().iter().map(|e| (e.path.clone(), e.size)).collect(),
            download,
            fomod_version: None,
            chosen: Vec::new(),
            plugin_flags,
        }
    }

    /// The fast facts of a FOMOD session: the plan of the choices so far (read outside the lock).
    fn session_input(&self, s: &SessionSnap, sid: &str, facts: &facts::BuildFacts, states: &HashMap<String, (bool, Option<String>)>) -> Input {
        let src = s.src.get();
        let download = DownloadMeta::read_for(&s.archive);
        let analysis = arc::analyze(src, &s.archive, download.as_ref(), &facts.mods, arc::AnalyzeOptions { cheap_reads: s.read_ok });
        let sizes: HashMap<String, u64> = src.files().iter().map(|e| (norm(&e.path), e.size)).collect();
        let name = if s.module.name.trim().is_empty() { analysis.suggested_name.clone() } else { s.module.name.clone() };
        let (requirements, section) = self.analyze_plan(src, &s.plan, &name, nexus_of(download.as_ref()), s.read_ok);
        let env = self.option_env(src, states, s.read_ok);
        let chosen = s
            .chosen
            .iter()
            .flat_map(|(n, plan)| {
                hints::option_hints(src, plan, &env).into_iter().filter(|h| h.severity == "critical").map(move |h| (n.clone(), h))
            })
            .collect::<Vec<(String, OptionHint)>>();
        let planned: Vec<Planned> = s
            .plan
            .resolved()
            .into_iter()
            .map(|f| Planned { dest: f.dest.clone(), source: f.source.clone(), size: sizes.get(&norm(&f.source)).copied().unwrap_or(0) })
            .collect();
        let partial = match &s.src {
            Shared::Archive(a) => a.format() == arc::Format::Zip,
            Shared::Dir(_) => true,
        };
        let plugin_flags = self.head_flags(src, s.random, partial, &planned);
        Input {
            archive: s.archive.clone(),
            session: Some(sid.to_string()),
            analysis,
            requirements,
            section,
            plan: Some(planned),
            files: src.files().iter().map(|e| (e.path.clone(), e.size)).collect(),
            download,
            fomod_version: s.module.version.clone(),
            chosen,
            plugin_flags,
        }
    }

    fn remember_docs(&self, archive: &Path, docs: &[Doc]) {
        *lock(&self.helper.last_docs) = Some((fold_case(&archive.display().to_string()).into_owned(), docs.to_vec()));
    }

    /// The background part: reads the archive within [`BUDGET`] (then the read is stopped, also
    /// inside a solid block), computes the ESL candidates when needed, looks up the Nexus
    /// requirements (`nexus`: the archive's Nexus mod id, not cached yet) and sends the full
    /// hints (`pending: false`) unless a newer request came. `false` when the task could not
    /// start (nothing will be sent).
    fn spawn_hints_task(&self, req: u64, input: Input, inline: Option<Contents>, runtime: Option<skse::Runtime>, nexus: Option<i64>) -> bool {
        let Some(core) = self.me.upgrade() else { return false };
        #[cfg(test)]
        if lock(&self.helper.hooks).fail_spawn {
            self.log("install hints: the background task did not start (test hook)");
            return false;
        }
        self.helper.running.fetch_add(1, Ordering::SeqCst);
        let spawned = std::thread::Builder::new().name("dxmod-install-hints".into()).spawn(move || {
            let current = move |c: &Core| c.helper.request.load(Ordering::SeqCst) == req;
            #[cfg(test)]
            {
                let delay = lock(&core.helper.hooks).background_delay_ms;
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(delay) && current(&core) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let contents = match inline {
                Some(c) => Some(c),
                None if current(&core) => core.read_within_budget(&input, runtime, &current),
                None => None,
            };
            let _ = core.helper_esl_candidates(true);
            let reqs = match nexus {
                Some(id) if current(&core) => match core.nexus_requirements(id) {
                    Ok(r) => Some(r),
                    Err(e) => {
                        core.log(&format!("install hints: Nexus requirements of mod {id} not read: {e}"));
                        None
                    }
                },
                _ => None,
            };
            if current(&core) {
                match core.helper_facts().and_then(|f| core.helper_ctx(f)) {
                    Ok(mut ctx) => {
                        ctx.nexus = reqs;
                        let out = hints::build(&input, contents.as_ref(), &ctx, false);
                        if let Some(c) = &contents {
                            core.remember_docs(&input.archive, &c.docs);
                        }
                        if current(&core) {
                            core.events.emit(EV_INSTALL_HINTS, serde_json::to_value(&out).unwrap_or_default());
                        }
                    }
                    Err(e) => core.log(&format!("install hints: background step failed: {e}")),
                }
            }
            core.helper.running.fetch_sub(1, Ordering::SeqCst);
        });
        match spawned {
            Ok(_) => true,
            Err(e) => {
                self.helper.running.fetch_sub(1, Ordering::SeqCst);
                self.log(&format!("install hints: the background task did not start: {e}"));
                false
            }
        }
    }

    /// Reads the archive's contents on a reader thread for at most [`BUDGET`]; past it (or when a
    /// newer request comes) the read is told to stop and the hints go without it.
    fn read_within_budget(&self, input: &Input, runtime: Option<skse::Runtime>, current: &dyn Fn(&Core) -> bool) -> Option<Contents> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let reader_input = input.clone();
        let reader_stop = stop.clone();
        #[cfg(test)]
        let (stall, saw) = {
            let h = lock(&self.helper.hooks);
            (h.reader_stall_ms, h.reader_stopped.clone())
        };
        let started = std::thread::Builder::new().name("dxmod-install-hints-read".into()).spawn(move || {
            #[cfg(test)]
            {
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(stall) && !reader_stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if reader_stop.load(Ordering::SeqCst) {
                    saw.store(true, Ordering::SeqCst);
                }
            }
            let got = ArchiveSource::open(&reader_input.archive)
                .ok()
                .map(|src| hints::read_contents(&src, &reader_input, runtime, &reader_stop))
                .filter(|c| c.complete);
            let _ = tx.send(got);
        });
        if started.is_err() {
            return None;
        }
        let t = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(c) => return c,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if !current(self) {
                        stop.store(true, Ordering::SeqCst);
                        return None;
                    }
                    if t.elapsed() >= BUDGET {
                        stop.store(true, Ordering::SeqCst);
                        self.log(&format!(
                            "install hints: reading {} took over {} ms; stopped, sent without it",
                            input.archive.display(),
                            BUDGET.as_millis()
                        ));
                        return None;
                    }
                }
            }
        }
    }

    // ----------------------------------------------------------------------------- cards

    /// The mods of the session for the cards: (instance, mods with their `installationFile`).
    fn card_mods(&self) -> AppResult<(Arc<doryx_core::Instance>, Vec<cards::ModFolder>)> {
        self.with_session(|s| {
            let mods: Vec<cards::ModFolder> = s
                .profile
                .mods
                .iter()
                .filter(|m| m.kind == doryx_core::ModKind::Regular && !m.is_separator)
                .map(|m| cards::ModFolder { name: m.name.clone(), installation_file: m.meta.as_ref().and_then(|x| x.installation_file.clone()) })
                .collect();
            Ok((s.instance.clone(), mods))
        })
    }

    /// After a successful install: first the cards follow the mods renamed or deleted in MO2
    /// since ([`cards::reconcile`]), then the card of `mod_name` (folder `mod_dir`) is written.
    /// Never fails the install: a problem is logged.
    pub(crate) fn write_mod_card(&self, archive: &Path, mod_name: &str, mod_dir: &Path, version: Option<String>) -> Option<ModCard> {
        let (instance, mods) = self.card_mods().ok()?;
        let dir = cards::cards_dir(&crate::recovery::instance_data_dir(&instance));
        let mods_dir = instance.paths.mods.clone();
        if dir.is_dir() && mods_dir.is_dir() {
            let (renamed, removed) = cards::reconcile(&dir, &mods, &|n: &str| mods_dir.join(n).is_dir());
            if renamed + removed > 0 {
                self.log(&format!("mod cards: {renamed} moved to renamed mods, {removed} removed with their mods"));
            }
        }
        let docs = match lock(&self.helper.last_docs).as_ref() {
            Some((a, d)) if *a == fold_case(&archive.display().to_string()) => d.clone(),
            _ => Vec::new(),
        };
        let installation_file = std::fs::read(mod_dir.join("meta.ini")).ok().and_then(|d| doryx_core::MetaIni::parse(&d).installation_file);
        let archive_name = archive.file_name().map(|n| n.to_string_lossy().into_owned());
        let card = cards::build(mod_name, mod_dir, version, archive_name, &docs);
        match cards::write(&dir, &card, installation_file) {
            Ok(()) => Some(card),
            Err(e) => {
                self.log(&format!("install: mod card of «{mod_name}» not written: {e}"));
                None
            }
        }
    }

    /// `getModCard`: the card of a mod (by its session id). Read-only: a mod renamed in MO2
    /// gets the card of its old name (exactly one candidate), which moves at the next install.
    pub fn get_mod_card(&self, mod_id: u32) -> AppResult<Option<ModCard>> {
        self.wait_ready();
        let name = self.with_session(|s| {
            s.ids.name(mod_id).map(str::to_string).ok_or_else(|| AppError::new("Мод не найден (список устарел, обновите его)"))
        })?;
        let (instance, mods) = self.card_mods()?;
        let dir = cards::cards_dir(&crate::recovery::instance_data_dir(&instance));
        let mods_dir = instance.paths.mods.clone();
        Ok(cards::find(&dir, &name, &mods, &|n: &str| mods_dir.join(n).is_dir()))
    }
}

/// The note of a final answer whose background part could not start.
fn not_started_hint() -> InstallHint {
    InstallHint {
        id: "program|no-background".into(),
        kind: "program",
        severity: Severity::Warning,
        step: Step::Needs,
        title: "Подробная проверка не запустилась".into(),
        text: "DXMod не смог запустить чтение архива в фоне: README, заголовки плагинов, скрипты, DLL и требования на Nexus не проверены. Остальные подсказки верны; чтобы попробовать ещё раз, откройте установку заново.".into(),
        evidence: Vec::new(),
        action: None,
        always_shown: false,
    }
}
