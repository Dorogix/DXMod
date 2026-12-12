//! The hints of «Помощник установки» (design note §3): what an archive needs, what to choose,
//! where it goes, what it overrides, what to rebuild and what to do after the install, judged
//! against the build. Pure computation over [`Input`] (the fast part: listing, analysis, plan,
//! requirements) and [`Contents`] (the read part: README documents, plugin record walks, SKSE
//! DLLs, scripts) — nothing here writes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use doryx_core::text::fold_case;
use doryx_core::{ConflictIndex, OriginKind};
use doryx_insight::buildview::{BuildView, Presence};
use doryx_insight::names::{self, Matcher};
use doryx_insight::plugin_scan::{self, LightClass, PluginScan};
use doryx_insight::readme::{self, Category, Doc, DocFormat, DocKind};
use doryx_insight::skse;
use doryx_insight::versions::{self, VersionFound, VersionSource};
use doryx_insight::{Requirement, SectionTarget};
use doryx_install::archive::layout::{Analysis, SameModRule};
use doryx_install::archive::DownloadMeta;
use doryx_install::fomod::OptionHint;
use doryx_install::source::ModSource;
use doryx_nexus::ModRequirement;

use super::facts::BuildFacts;
use super::{EslCandidate, HintAction, InstallHint, InstallHints, InstallSlots, Severity, Step, Suggestions};
use crate::vdata::tree::VTree;

/// Plugins read for the record walk at most this big.
const MAX_PLUGIN: u64 = plugin_scan::MAX_PLUGIN_BYTES;
/// Scripts read per archive at most.
const MAX_SCRIPTS: usize = 4000;

/// A planned file: destination inside the mod, source inside the archive, size.
#[derive(Debug, Clone)]
pub(crate) struct Planned {
    pub dest: String,
    pub source: String,
    pub size: u64,
}

/// The fast part of an archive's facts.
#[derive(Debug, Clone)]
pub(crate) struct Input {
    pub archive: std::path::PathBuf,
    pub session: Option<String>,
    pub analysis: Analysis,
    pub requirements: Vec<Requirement>,
    pub section: Option<SectionTarget>,
    /// `None`: a FOMOD installer judged without a session (its choices are unknown).
    pub plan: Option<Vec<Planned>>,
    /// Every file of the archive (or of the extracted FOMOD session): (path, size).
    pub files: Vec<(String, u64)>,
    pub download: Option<DownloadMeta>,
    /// FOMOD `info.xml` `<Version>` of a session (`ModuleInfo.version`).
    pub fomod_version: Option<String>,
    /// Option hints of the options chosen so far (critical ones): (option name, hint).
    pub chosen: Vec<(String, OptionHint)>,
    /// ESL flags of the plan's root plugins read from their 24-byte headers (lower-case name →
    /// light), for random-access sources: the slots are right before the contents are read.
    pub plugin_flags: HashMap<String, bool>,
}

/// What was read from the archive.
#[derive(Debug, Clone, Default)]
pub(crate) struct Contents {
    /// Lower-case plugin file name → record walk.
    pub plugins: HashMap<String, PluginScan>,
    /// SKSE DLLs: (file name, Russian refusal when SKSE will not load it).
    pub dlls: Vec<(String, Option<String>)>,
    pub scripts: Vec<doryx_insight::pex::PexInfo>,
    pub docs: Vec<Doc>,
    pub fomod_info_version: Option<String>,
    /// Every wanted file was read (the budget did not run out).
    pub complete: bool,
}

fn file_name(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

fn lower_ext(p: &str) -> String {
    p.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn is_plugin(p: &str) -> bool {
    matches!(lower_ext(p).as_str(), "esp" | "esm" | "esl")
}

fn root_plugin(dest: &str) -> bool {
    !dest.contains(['/', '\\']) && is_plugin(dest)
}

fn is_root_dest(dest: &str) -> bool {
    dest.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("root/"))
}

fn skse_dll(dest: &str) -> bool {
    let l = dest.to_lowercase().replace('\\', "/");
    l.starts_with("skse/plugins/") && l.matches('/').count() == 2 && l.ends_with(".dll")
}

fn script(dest: &str) -> bool {
    let l = dest.to_lowercase().replace('\\', "/");
    l.starts_with("scripts/") && l.matches('/').count() == 1 && l.ends_with(".pex")
}

/// The folder holding `fomod/` (`""` = root) of a file list.
fn fomod_info_path(files: &[(String, u64)], root: Option<&str>) -> Option<String> {
    let root = root?;
    let want = if root.is_empty() { "fomod/info.xml".to_string() } else { format!("{root}/fomod/info.xml") };
    files.iter().find(|(p, _)| p.eq_ignore_ascii_case(&want)).map(|(p, _)| p.clone())
}

/// Largest plugin whose header is read from a source that reads whole files (a non-solid 7z,
/// RAR); a zip or a folder reads just the header of any plugin.
pub(crate) const HEAD_WHOLE_MAX: u64 = 4 << 20;

/// The ESL flag (TES4 record flag 0x200) of the root plugins of `plan`, from their 24-byte
/// headers (`layout.rs` reads the same header for the Skyrim LE check). For random-access or
/// extracted sources only: a zip or a folder reads just those bytes; other sources read the
/// whole file, so only plugins up to `whole_max` bytes.
pub(crate) fn plugin_flags(src: &dyn ModSource, plan: &[Planned], whole_max: u64) -> HashMap<String, bool> {
    plan.iter()
        .filter(|p| root_plugin(&p.dest) && p.size <= whole_max)
        .take(64)
        .filter_map(|p| {
            let head = src.read_head(&p.source, 24).ok()?;
            (head.len() >= 12 && &head[..4] == b"TES4")
                .then(|| (file_name(&p.dest).to_lowercase(), u32::from_le_bytes([head[8], head[9], head[10], head[11]]) & 0x200 != 0))
        })
        .collect()
}

/// The documents worth reading (README-type files, at most [`readme::MAX_DOCS`], shallow first).
pub(crate) fn doc_candidates(files: &[(String, u64)]) -> Vec<(String, readme::Found)> {
    let mut v: Vec<(String, readme::Found)> = files
        .iter()
        .filter_map(|(p, s)| readme::find(p, *s).map(|f| (p.clone(), f)))
        .collect();
    v.sort_by_key(|(p, f)| (f.kind != DocKind::Readme, p.matches(['/', '\\']).count(), p.to_lowercase()));
    v.truncate(readme::MAX_DOCS);
    v
}

/// Reads the documents, the plugins, DLLs and scripts of the plan from `src`. Setting `cancel`
/// stops the read (inside a solid 7z block at the next entry); a stopped read is not
/// `complete`.
pub(crate) fn read_contents(src: &dyn ModSource, input: &Input, runtime: Option<skse::Runtime>, cancel: &AtomicBool) -> Contents {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let mut out = Contents::default();
    let docs = doc_candidates(&input.files);
    let info = fomod_info_path(&input.files, input.analysis.fomod_root.as_deref());
    let plan = input.plan.as_deref().unwrap_or(&[]);
    let plugins: Vec<&Planned> = plan.iter().filter(|p| root_plugin(&p.dest) && p.size <= MAX_PLUGIN).collect();
    let dlls: Vec<&Planned> = plan.iter().filter(|p| skse_dll(&p.dest) && p.size <= doryx_insight::files::MAX_DLL_BYTES).collect();
    let scripts: Vec<&Planned> = plan
        .iter()
        .filter(|p| script(&p.dest) && p.size <= doryx_insight::files::MAX_SMALL_BYTES)
        .take(MAX_SCRIPTS)
        .collect();
    let mut wanted: Vec<&str> = docs.iter().map(|(p, _)| p.as_str()).collect();
    wanted.extend(info.as_deref());
    wanted.extend(plugins.iter().map(|p| p.source.as_str()));
    wanted.extend(dlls.iter().map(|p| p.source.as_str()));
    wanted.extend(scripts.iter().map(|p| p.source.as_str()));
    if cancelled() {
        return out;
    }
    let got = src.read_many_until(&wanted, cancel);
    if cancelled() {
        return out;
    }
    let mut it = got.into_iter();
    for (path, found) in &docs {
        if let Some(Ok(bytes)) = it.next()
            && let Some(doc) = readme::read(path, &bytes, *found)
        {
            out.docs.push(doc);
        }
    }
    if info.is_some()
        && let Some(Ok(bytes)) = it.next()
    {
        let (text, _) = readme::decode(&bytes);
        let tag = |name: &str| -> Option<String> {
            let lower = text.to_lowercase();
            let open = lower.find(&format!("<{name}"))?;
            let start = open + lower[open..].find('>')? + 1;
            let end = start + lower[start..].find(&format!("</{name}>"))?;
            text.get(start..end).map(|s| s.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>").trim().to_string())
        };
        out.fomod_info_version = tag("version").filter(|v| !v.is_empty());
        if let Some(d) = tag("description").filter(|d| d.chars().filter(|c| c.is_alphabetic()).count() >= 20) {
            out.docs.push(readme::from_text("fomod/info.xml", DocKind::FomodInfo, DocFormat::Html, &d));
        }
    }
    for p in &plugins {
        if let Some(Ok(bytes)) = it.next() {
            out.plugins.insert(file_name(&p.dest).to_lowercase(), plugin_scan::scan(&bytes));
        }
    }
    for p in &dlls {
        if let Some(Ok(bytes)) = it.next() {
            let refusal = match (skse::parse_pe(&bytes), runtime) {
                (Ok(pe), Some(rt)) if pe.is_skse_plugin() || !pe.x64 => skse::load_verdict(&pe, &rt).map(|r| r.text),
                _ => None,
            };
            out.dlls.push((file_name(&p.dest).to_string(), refusal));
        }
    }
    for _ in &scripts {
        if let Some(Ok(bytes)) = it.next()
            && let Ok(info) = doryx_insight::pex::parse(&bytes)
        {
            out.scripts.push(info);
        }
    }
    // A `.meta` file description (Nexus) is read like a README.
    if let Some(d) = input.download.as_ref().and_then(|d| d.description.clone()) {
        let format = if d.contains('[') && d.contains(']') { DocFormat::Bbcode } else { DocFormat::Html };
        out.docs.push(readme::from_text(".meta", DocKind::Readme, format, &d));
    }
    out.complete = true;
    out
}

// ----------------------------------------------------------------------------- the context

/// The build side of the hints, taken from the session.
pub(crate) struct Ctx {
    pub facts: Arc<BuildFacts>,
    pub build: BuildView,
    /// Folded plugin name → (active, light, providing mod).
    pub plugins: HashMap<String, (bool, bool, String)>,
    pub full_before: usize,
    pub light_before: usize,
    pub index: Option<Arc<ConflictIndex>>,
    /// The virtual Data tree of the current index with its archive layer (scripts in BSAs).
    pub tree: Option<Arc<VTree>>,
    pub esl: Option<Arc<Vec<(String, &'static str)>>>,
    /// The list (name, separator, priority) for the section end of a new mod.
    pub list: Vec<(String, bool)>,
    pub game_version: Option<String>,
    /// Frameworks the README matcher knows.
    pub frameworks: Vec<doryx_insight::data::Framework>,
    /// The build uses Synthesis (an active `Synthesis.esp`).
    pub synthesis: bool,
    /// The requirements of the archive's Nexus page (API v2), when looked up.
    pub nexus: Option<Arc<Vec<ModRequirement>>>,
}

/// Mods DXMod knows besides the frameworks table, for the README matcher: the starter pack's
/// mods (read once).
pub(crate) fn known_mods() -> &'static [names::KnownMod] {
    static KNOWN: std::sync::OnceLock<Vec<names::KnownMod>> = std::sync::OnceLock::new();
    KNOWN.get_or_init(|| known_of(&crate::starter::Manifest::load()))
}

/// The starter pack's mods as known mods: the full name, its parts around « - » and a one-word
/// abbreviation in brackets, the plugins' names («XP32 Maximum Skeleton Special Extended -
/// XPMSSE» → also «XPMSSE» and, from `XPMSE.esp`, «XPMSE»), the Data files that show the mod
/// in the build and its Nexus page.
pub(crate) fn known_of(m: &crate::starter::Manifest) -> Vec<names::KnownMod> {
    m.mods
        .iter()
        .map(|pm| {
            let full = pm.entry.name.trim();
            let mut all: Vec<String> = vec![full.to_string()];
            all.extend(full.split(" - ").map(|p| p.trim().to_string()));
            if let Some((a, b)) = full.split_once(" (") {
                let abbr = b.trim_end_matches(')').trim();
                all.push(a.trim().to_string());
                if !abbr.contains(' ') {
                    all.push(abbr.to_string());
                }
            }
            for f in &pm.signatures {
                let file = f.rsplit('/').next().unwrap_or(f);
                if doryx_insight::plugin::is_plugin_name(file)
                    && let Some((stem, _)) = file.rsplit_once('.')
                {
                    all.push(stem.to_string());
                }
            }
            let mut names: Vec<String> = Vec::new();
            for n in all {
                if !n.is_empty() && !names.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                    names.push(n);
                }
            }
            let files = pm.signatures.iter().filter(|f| !f.to_lowercase().ends_with(".exe")).cloned().collect();
            names::KnownMod { names, files, nexus_id: pm.entry.nexus_mod_id }
        })
        .collect()
}

fn hint(id: String, kind: &'static str, severity: Severity, step: Step, title: String, text: String) -> InstallHint {
    InstallHint { id, kind, severity, step, title, text, evidence: Vec::new(), action: None, always_shown: severity == Severity::Critical }
}

fn quoted(names: &[String], max: usize) -> String {
    let shown: Vec<String> = names.iter().take(max).map(|n| format!("«{n}»")).collect();
    let more = names.len().saturating_sub(max);
    if more > 0 { format!("{} и ещё {more}", shown.join(", ")) } else { shown.join(", ") }
}

fn count(n: usize, forms: [&'static str; 3]) -> String {
    crate::ru::count(n, forms)
}

/// A shim, bridge or adapter by its name.
fn shim_name(name: &str) -> bool {
    let l = name.to_lowercase();
    ["shim", "bridge", "adapter", "compat layer", "переходник"].iter().any(|w| l.contains(w))
}

/// Facts the hints share.
struct Derived {
    new_full: Vec<String>,
    new_light: Vec<String>,
    /// Plugins whose ESL flag was not read and that the build does not have.
    unknown_flag: Vec<String>,
    /// One of them is bigger than [`HEAD_WHOLE_MAX`] (its header is read only from a zip or a
    /// folder); otherwise the archive was not read at all (solid, or the time ran out).
    unknown_big: bool,
    full_after: usize,
    light_after: usize,
    version: Option<versions::VersionPick>,
    wip: bool,
    new_quests: u32,
    scripts: usize,
    language: Option<&'static str>,
    existing: Option<String>,
    replacing: bool,
}

/// Builds the hints of `input` (and `contents`, when read) against `ctx`.
pub(crate) fn build(input: &Input, contents: Option<&Contents>, ctx: &Ctx, pending: bool) -> InstallHints {
    let a = &input.analysis;
    let archive_file = file_name(&input.archive.to_string_lossy()).to_string();
    let plan: &[Planned] = input.plan.as_deref().unwrap_or(&[]);
    let mut hints: Vec<InstallHint> = Vec::new();
    let mut docs: Vec<Doc> = contents.map(|c| c.docs.clone()).unwrap_or_default();
    let matcher = Matcher::new(&ctx.facts.refs, &ctx.build, &ctx.frameworks).with_known(known_mods());
    for d in &mut docs {
        d.match_items(&matcher);
    }

    // ----- shared facts
    let same = a.same_mod.as_ref();
    let replacing = same.is_some_and(|s| !s.replacer) && a.existing_mod.is_some();
    let existing = a.existing_mod.clone().filter(|_| replacing);
    let mut new_full = Vec::new();
    let mut new_light = Vec::new();
    let mut unknown_flag = Vec::new();
    let mut unknown_big = false;
    let (mut full_after, mut light_after) = (ctx.full_before, ctx.light_before);
    for p in plan.iter().filter(|p| root_plugin(&p.dest)) {
        let name = file_name(&p.dest).to_string();
        let lower = name.to_lowercase();
        let present = ctx.plugins.get(fold_case(&name).as_ref());
        // The ESL flag: `.esl`, the record walk, the header read, else unknown (a solid archive
        // not read yet, or the budget ran out).
        let flag = if lower_ext(&name) == "esl" {
            Some(true)
        } else {
            contents.and_then(|c| c.plugins.get(&lower)).map(|s| s.light_flag).or_else(|| input.plugin_flags.get(&lower).copied())
        };
        let light = match (flag, present) {
            (Some(l), _) => l,
            // Unknown: the same plugin of the build tells (an update keeps its flag).
            (None, Some((_, was_light, _))) => *was_light,
            // Unknown and new: neither slot is counted; a warning says so (never critical).
            (None, None) => {
                unknown_big |= p.size > HEAD_WHOLE_MAX;
                unknown_flag.push(name);
                continue;
            }
        };
        let counted = present.is_some_and(|(active, was_light, _)| *active && *was_light == light);
        if light {
            new_light.push(name);
            if !counted {
                light_after += 1;
            }
        } else {
            new_full.push(name);
            if !counted {
                full_after += 1;
            }
        }
    }
    // Versions.
    let mut found: Vec<VersionFound> = Vec::new();
    if let Some(v) = input.download.as_ref().and_then(|d| d.version.clone()).filter(|v| versions::clean_nexus(v).is_some()) {
        found.push(VersionFound { version: v, source: VersionSource::Meta, evidence: format!("{archive_file}.meta") });
    }
    let (_, nexus_id, nexus_version) = doryx_install::archive::layout::parse_archive_name(&archive_file);
    match (nexus_id, nexus_version) {
        (Some(_), Some(v)) if versions::clean_nexus(&v).is_some() => {
            found.push(VersionFound { version: v, source: VersionSource::NexusName, evidence: archive_file.clone() })
        }
        _ => {
            if let Some(v) = versions::from_file_name(&archive_file) {
                found.push(VersionFound { version: v, source: VersionSource::FileName, evidence: archive_file.clone() });
            }
        }
    }
    if let Some(v) = input.fomod_version.clone().or_else(|| contents.and_then(|c| c.fomod_info_version.clone())).and_then(|v| versions::clean(&v)) {
        found.push(VersionFound { version: v, source: VersionSource::Fomod, evidence: "fomod/info.xml".into() });
    }
    if let Some(d) = docs.iter().find(|d| d.kind == DocKind::Readme && d.path != ".meta")
        && let Some((v, line)) = d.text.as_deref().and_then(versions::from_readme)
    {
        found.push(VersionFound { version: v, source: VersionSource::Readme, evidence: format!("{}:{line}", d.path) });
    }
    let version = versions::pick(&found);
    let readme_head = docs
        .iter()
        .find(|d| d.kind == DocKind::Readme)
        .and_then(|d| d.text.as_deref())
        .map(|t| t.lines().take(6).collect::<Vec<_>>().join(" ").to_lowercase())
        .unwrap_or_default();
    let name_words = archive_file.to_lowercase().replace(['_', '-', '.', '(', ')', '[', ']'], " ");
    let wip = name_words.split_whitespace().any(|w| w == "wip")
        || archive_file.to_lowercase().contains("w.i.p")
        || readme_head.contains("w.i.p")
        || readme_head.split(|c: char| !c.is_alphanumeric()).any(|w| w == "wip")
        || readme_head.contains("work in progress");
    let new_quests: u32 = contents.map_or(0, |c| c.plugins.values().map(|s| s.new_of("QUST")).sum());
    let scripts = plan.iter().filter(|p| script(&p.dest)).count();
    let language = language_of(plan, &input.files, contents, &archive_file);
    let d = Derived { new_full, new_light, unknown_flag, unknown_big, full_after, light_after, version, wip, new_quests, scripts, language, existing, replacing };

    // ----- 1. needs: requirements, layout problems, SKSE DLLs, slots, soft dependencies, README
    let option_masters: HashSet<String> = input.chosen.iter().filter_map(|(_, h)| h.text.strip_prefix("нет мастера: ").map(|m| m.to_lowercase())).collect();
    for r in input.requirements.iter().filter(|r| r.severity == doryx_insight::Severity::Required) {
        let master = r.id.strip_prefix("master:").map(str::to_lowercase);
        if master.as_ref().is_some_and(|m| option_masters.contains(m)) {
            continue; // the FOMOD option hint says it
        }
        let (sev, title, text) = match r.status {
            doryx_insight::ReqStatus::Missing => (
                Severity::Critical,
                format!("Нет: {}", r.name),
                format!("Без «{}» этот мод не заработает ({}). Установите его сначала.", r.name, r.reason),
            ),
            doryx_insight::ReqStatus::Disabled => (
                Severity::Critical,
                format!("Выключен: {}", r.name),
                format!(
                    "«{}» есть в сборке{}, но выключен. Включите его, иначе этот мод не заработает ({}).",
                    r.name,
                    r.provider.as_deref().map(|p| format!(" (мод «{p}»)")).unwrap_or_default(),
                    r.reason
                ),
            ),
            doryx_insight::ReqStatus::Unknown => (
                Severity::Warning,
                format!("Не удалось проверить: {}", r.name),
                format!("Мод требует «{}» ({}), но DXMod не смог проверить, есть ли он в сборке.", r.name, r.reason),
            ),
            doryx_insight::ReqStatus::Ok => continue,
        };
        let mut h = hint(format!("requirement|{}", r.id), "requirement", sev, Step::Needs, title, text);
        h.evidence.push(r.reason.clone());
        if r.status == doryx_insight::ReqStatus::Missing {
            h.action = r.url.clone().map(|url| HintAction::OpenUrl { url });
        }
        hints.push(h);
    }
    for (name, hint_) in &input.chosen {
        let mut h = hint(
            format!("fomod-option|{name}"),
            "fomod-option",
            if hint_.severity == "critical" { Severity::Critical } else { Severity::Warning },
            Step::Choose,
            format!("Вариант «{name}»: {}", hint_.text),
            hint_.detail.clone(),
        );
        h.evidence.push(format!("вариант установщика: {name}"));
        hints.push(h);
    }
    layout_hints(a, &mut hints);
    if let Some(c) = contents {
        for (dll, refusal) in &c.dlls {
            if let Some(why) = refusal {
                let game = ctx.game_version.as_deref().unwrap_or("?");
                let mut h = hint(
                    format!("skse-dll|{dll}"),
                    "skse-dll",
                    Severity::Critical,
                    Step::Needs,
                    format!("DLL не загрузится: {dll}"),
                    format!("Плагин SKSE «{dll}» не загрузится на вашей игре {game}: {why}. Нужна версия мода для {game}."),
                );
                h.evidence.push(format!("SKSE/Plugins/{dll}"));
                hints.push(h);
            }
        }
    }
    slots_hint(&d, ctx, &mut hints);
    soft_deps(input, contents, ctx, &mut hints);
    readme_hints(&docs, &mut hints);
    if let Some(reqs) = &ctx.nexus {
        nexus_hints(reqs, input, &matcher, &mut hints);
    }

    // ----- 2. choose: ESL of the new plugins
    if let Some(c) = contents {
        for name in &d.new_full {
            let Some(s) = c.plugins.get(&name.to_lowercase()).filter(|s| s.ok) else { continue };
            let class = s.light_class(false);
            let (sev, title, text) = match class {
                LightClass::NoNewRecords | LightClass::Flag | LightClass::Flag171 => (
                    Severity::Tip,
                    format!("«{name}» можно сделать лёгким (ESL)"),
                    format!(
                        "У плагина {} с номерами в пределах лёгкого: с флагом ESL он не займёт полный слот. \
                         Безопасно, только пока мод не попал в ваши сохранения. DXMod сам этого не делает.",
                        count(s.new_records as usize, ["новая запись", "новые записи", "новых записей"])
                    ),
                ),
                LightClass::NeedsHedr171 => (
                    Severity::Info,
                    format!("«{name}»: ESL только с заголовком 1.71"),
                    "Номера новых записей ниже 0x800: флаг ESL подойдёт, только если поднять версию заголовка до 1.71 (в xEdit). DXMod этого не делает.".into(),
                ),
                LightClass::Renumber | LightClass::Impossible => (
                    Severity::Info,
                    "Сделать лёгким (ESL) нельзя без перенумерации".into(),
                    format!(
                        "«{name}» добавляет {} с номерами до 0x{:06X} — для флага ESL их пришлось бы перенумеровать. DXMod этого не делает.",
                        count(s.new_records as usize, ["новую запись", "новые записи", "новых записей"]),
                        s.new_max.unwrap_or(0)
                    ),
                ),
                LightClass::Light => continue,
            };
            let mut h = hint(format!("esl|{name}"), "esl", sev, Step::Choose, title, text);
            h.evidence = vec![
                count(s.new_records as usize, ["новая запись", "новые записи", "новых записей"]),
                format!("ID 0x{:06X}–0x{:06X}", s.new_min.unwrap_or(0), s.new_max.unwrap_or(0)),
                format!("HEDR {:.2}", s.hedr.unwrap_or(0.0)),
            ];
            hints.push(h);
        }
    }

    // ----- 3. place: same mod, name, section, version
    let mut suggestions = Suggestions { name: None, section: None, version: None, existing_mod: None, mode: None };
    if let Some(sm) = same {
        if sm.replacer {
            let why = match sm.other_page {
                Some(_) => "Он с другой страницы Nexus — это патч, исправление или перевод",
                None => "Похоже на перевод или замену",
            };
            let mut h = hint(
                format!("same-mod|{}", sm.mod_name),
                "same-mod",
                Severity::Warning,
                Step::Place,
                format!("Заменяет файлы мода «{}»", sm.mod_name),
                format!(
                    "Архив ставит те же файлы, что и мод «{}» ({}). {why}: ставьте его ниже «{}», чтобы его файлы победили. Это не обновление — «Заменить» не нужно.",
                    sm.mod_name,
                    sm.reason(),
                    sm.mod_name
                ),
            );
            h.evidence.push(sm.reason());
            hints.push(h);
        } else if let Some(existing) = &a.existing_mod {
            let installed = ctx.facts.mod_state(existing).and_then(|s| s.2.clone()).filter(|v| !versions::is_date_version(v));
            let new_v = d.version.as_ref().map(|p| p.chosen.version.clone());
            let (sev, extra) = match (&installed, &new_v) {
                (Some(old), Some(new)) => match versions::compare(new, old) {
                    Some(std::cmp::Ordering::Greater) => (Severity::Warning, format!(" Сейчас стоит {old}, в архиве {new}.")),
                    Some(std::cmp::Ordering::Equal) => (Severity::Warning, format!(" Эта же версия ({new}) уже стоит.")),
                    Some(std::cmp::Ordering::Less) => {
                        (Severity::Warning, format!(" Внимание: в архиве {new} — это СТАРЕЕ установленной {old}."))
                    }
                    None => (Severity::Warning, String::new()),
                },
                _ => (Severity::Warning, String::new()),
            };
            let why = a.existing_reason.clone().unwrap_or_else(|| sm.reason());
            let mut h = hint(
                format!("same-mod|{existing}"),
                "same-mod",
                sev,
                Step::Place,
                format!("Это обновление «{existing}»"),
                format!(
                    "Этот мод уже стоит как «{existing}» ({why}).{extra} «Заменить» сохранит папку, ваши заметки и место в списке."
                ),
            );
            h.evidence.push(why);
            if sm.rule == SameModRule::Files && sm.scripts > 0 {
                h.evidence.push(format!("скриптов совпало: {} из {}", sm.scripts, sm.archive_scripts));
            }
            h.action = Some(HintAction::Replace { existing: existing.clone() });
            hints.push(h);
            suggestions.existing_mod = Some(existing.clone());
            suggestions.name = Some(existing.clone());
            suggestions.mode = Some("replace");
        }
    }
    if suggestions.mode.is_none() {
        suggestions.mode = if a.existing_mod.is_none() { Some("new") } else { None };
        naming_hints(input, contents, ctx, &mut suggestions, &mut hints);
    }
    if let Some(p) = &d.version {
        let v = p.chosen.version.clone();
        let mut sources = vec![p.chosen.source.ru()];
        sources.extend(p.agree.iter().map(|f| f.source.ru()));
        sources.dedup();
        let mut text = format!("Версия {v} — {}. Она запишется в сведения о моде вместо даты установки.", sources.join(" и "));
        if !p.disagree.is_empty() {
            let others: Vec<String> = p.disagree.iter().map(|f| format!("{} {}", f.source.ru(), f.version)).collect();
            text.push_str(&format!(" Другие источники говорят иначе ({}), проверьте.", others.join(", ")));
        }
        let mut h = hint(format!("version|{v}"), "version", Severity::Info, Step::Place, format!("Версия {v}"), text);
        h.evidence = std::iter::once(&p.chosen).chain(&p.agree).chain(&p.disagree).map(|f| f.evidence.clone()).collect();
        h.action = Some(HintAction::SetVersion { version: v.clone() });
        hints.push(h);
        suggestions.version = Some(v);
    }

    // ----- 4. overrides: files of other mods
    file_conflicts(input, ctx, &d, &suggestions, &mut hints);

    // ----- 5. rebuild
    regen_hints(plan, contents, &docs, ctx, &d, &mut hints);

    // ----- 6. after: translation, try-on
    match d.language {
        Some("ru") => hints.push(hint("translation|ru".into(), "translation", Severity::Info, Step::After, "Есть русский текст".into(), "Внутри есть русский текст: предметы, книги или меню будут на русском.".into())),
        Some("ru-partial") => hints.push(hint(
            "translation|ru-partial".into(),
            "translation",
            Severity::Info,
            Step::After,
            "Русский частично".into(),
            "Внутри есть русский перевод части текста (например, меню MCM), остальное — на английском.".into(),
        )),
        Some(_) => hints.push(hint(
            "translation|en".into(),
            "translation",
            Severity::Info,
            Step::After,
            "Только английский".into(),
            "Русского перевода внутри нет: меню MCM, книги и диалоги будут на английском.".into(),
        )),
        None => {}
    }
    let root_files = a.root_files > 0;
    if !root_files && (d.wip || d.scripts >= 20 || d.new_quests >= 3) {
        let mut why = Vec::new();
        if d.wip {
            why.push("это WIP-версия (в разработке)".to_string());
        }
        if d.scripts >= 20 {
            why.push(count(d.scripts, ["скрипт", "скрипта", "скриптов"]));
        }
        if d.new_quests >= 3 {
            why.push(count(d.new_quests as usize, ["квест", "квеста", "квестов"]));
        }
        let mut h = hint(
            "try-on|risky".into(),
            "try-on",
            Severity::Tip,
            Step::After,
            if d.wip { "Мод в разработке — сначала примерьте".into() } else { "Большой мод — сначала примерьте".into() },
            format!(
                "{}. «Примерить» запустит игру с модом в тестовом профиле — ваш профиль и сейвы не изменятся.",
                capitalize(&why.join(", "))
            ),
        );
        h.evidence = why;
        h.action = Some(HintAction::TryOn);
        hints.push(h);
    }

    hints.sort_by_key(|h| (h.step, h.severity));
    let slots = InstallSlots {
        full_before: ctx.full_before,
        full_after: d.full_after,
        max_full: doryx_core::plugins::MAX_FULL_PLUGINS,
        light_after: d.light_after,
        max_light: doryx_core::plugins::MAX_LIGHT_PLUGINS,
        new_full: d.new_full.clone(),
        new_light: d.new_light.clone(),
        unknown_flag: d.unknown_flag.clone(),
        esl_candidates: ctx
            .esl
            .as_ref()
            .map(|v| v.iter().map(|(p, how)| EslCandidate { plugin: p.clone(), how }).collect())
            .unwrap_or_default(),
    };
    let summary = summary(&hints, &slots, &d, &docs);
    InstallHints {
        archive: input.archive.display().to_string(),
        session: input.session.clone(),
        pending,
        hints,
        suggestions,
        slots,
        language: d.language,
        readme: docs,
        summary,
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The analysis warnings as hints: a program, files next to the game, Skyrim LE, other layout
/// problems.
fn layout_hints(a: &Analysis, hints: &mut Vec<InstallHint>) {
    for (i, w) in a.warnings.iter().enumerate() {
        let (kind, sev, title) = if w.contains("Похоже на программу") {
            ("program", Severity::Critical, "Это программа, а не мод")
        } else if w.contains("папку Root мода") {
            ("program", Severity::Critical, "Файлы рядом с игрой")
        } else if w.contains("Skyrim LE") {
            ("game-version", Severity::Critical, "Мод для старого Skyrim LE")
        } else {
            ("program", Severity::Warning, "Особенности архива")
        };
        let mut text = w.clone();
        if title == "Файлы рядом с игрой" {
            text.push_str(" Это нормально для SKSE и ENB, но такой мод нельзя «примерить».");
        }
        let mut h = hint(format!("{kind}|{i}"), kind, sev, Step::Needs, title.to_string(), text);
        h.evidence.push(a.archive.rsplit(['/', '\\']).next().unwrap_or(&a.archive).to_string());
        hints.push(h);
    }
}

fn slots_hint(d: &Derived, ctx: &Ctx, hints: &mut Vec<InstallHint>) {
    let max = doryx_core::plugins::MAX_FULL_PLUGINS;
    let (before, after) = (ctx.full_before, d.full_after);
    if !d.unknown_flag.is_empty() {
        // Never critical: the plugin may well be light.
        let names = quoted(&d.unknown_flag, 3);
        let if_full = after + d.unknown_flag.len();
        // The real reason: a big plugin in an archive read only whole (7z, RAR), or an archive
        // compressed as one block that was not read in time.
        let why = if d.unknown_big {
            "плагин большой (больше 4 МБ), а из этого архива его можно прочитать только целиком — чтобы не задерживать проверку, он не читался"
        } else {
            "плагин не прочитан — архив сжат одним блоком, и читать его целиком долго"
        };
        let over = if if_full > max {
            format!(" — больше предела {max}, и тогда он не загрузится")
        } else if if_full == max {
            " — последний свободный слот".to_string()
        } else {
            String::new()
        };
        let mut h = hint(
            format!("slots|unknown|{}", d.unknown_flag.join("|")),
            "slots",
            Severity::Warning,
            Step::Needs,
            format!("Флаг ESL не проверен: {names}"),
            format!(
                "DXMod не прочитал заголовок {names}: {why}. Если плагин лёгкий (ESL), слот не нужен. Если полный — станет {if_full} из {max}{over}. После установки проверьте его во вкладке «Плагины»."
            ),
        );
        h.evidence.push(format!("полных плагинов сейчас: {before}"));
        h.evidence.extend(d.unknown_flag.iter().map(|n| format!("{n}: флаг ESL не проверен")));
        hints.push(h);
    }
    if d.new_full.is_empty() {
        return;
    }
    let names = quoted(&d.new_full, 3);
    let esl: Vec<String> = ctx.esl.as_ref().map(|v| v.iter().map(|(p, _)| p.clone()).collect()).unwrap_or_default();
    let free_note = if after >= max && !esl.is_empty() {
        format!(
            " Без перенумерации лёгкими можно сделать {} сборки: {} (только пока они не попали в сохранения).",
            count(esl.len(), ["плагин", "плагина", "плагинов"]),
            esl.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
        )
    } else {
        String::new()
    };
    let (sev, title, text) = if after > max {
        (
            Severity::Critical,
            format!("Слотов нет: {after} из {max}"),
            format!(
                "{names} — полный плагин, а в сборке уже {before} полных из {max}: это предел игры, плагин не загрузится. Выключите какой-нибудь полный плагин или не ставьте этот мод.{free_note}"
            ),
        )
    } else if after == max && after > before {
        (
            Severity::Warning,
            format!("Займёт последний слот: {after} из {max}"),
            format!("{names} — полный плагин. Он займёт последний свободный слот: следующий полный плагин уже не поместится.{free_note}"),
        )
    } else if after == before {
        (Severity::Info, format!("Слоты не меняются: {after} из {max}"), format!("{names} уже стоит в сборке: замена не займёт новый слот."))
    } else {
        (Severity::Info, format!("Слоты {before} → {after} из {max}"), format!("{names} займёт полный слот: станет {after} из {max}."))
    };
    let mut h = hint(format!("slots|{}", d.new_full.join("|")), "slots", sev, Step::Needs, title, text);
    h.evidence.push(format!("полных плагинов сейчас: {before}"));
    h.evidence.extend(d.new_full.iter().map(|n| format!("{n}: без флага ESL")));
    hints.push(h);
}

/// How a requirement of the archive's Nexus page stands in the build: by its Nexus mod id (the
/// mod's page, [`crate::nexus::meta_page_id`], an enabled mod first), else by name like a README
/// line. `None` for a
/// requirement of another game.
pub(crate) fn nexus_requirement_state(r: &ModRequirement, matcher: &Matcher) -> Option<names::ItemMatch> {
    if r.game_id.is_some_and(|g| g != doryx_nexus::GAME_ID) {
        return None;
    }
    if let Some(id) = r.mod_id {
        let by_id: Vec<&names::ModRef> = matcher.mods.iter().filter(|m| m.mod_id == Some(id)).collect();
        if let Some(m) = by_id.iter().find(|m| m.enabled).or(by_id.first()) {
            return Some(names::ItemMatch {
                mod_name: Some(m.name.clone()),
                status: if m.enabled { doryx_insight::ReqStatus::Ok } else { doryx_insight::ReqStatus::Disabled },
                how: Some(names::MatchHow::Nexus),
                framework: None,
                shim: false,
                nexus_id: None,
            });
        }
    }
    if r.mod_name.trim().is_empty() {
        return Some(names::ItemMatch { mod_name: None, status: doryx_insight::ReqStatus::Unknown, how: None, framework: None, shim: false, nexus_id: None });
    }
    Some(matcher.match_item(&r.mod_name))
}

/// A Nexus requirement the author calls optional (its notes: «optional», «recommended»…).
pub(crate) fn nexus_optional(r: &ModRequirement) -> bool {
    let n = r.notes.to_lowercase();
    ["optional", "recommended", "not required", "soft", "необязатель", "по желанию", "рекоменд"].iter().any(|w| n.contains(w))
}

/// Stage B (design note §5, hint #20): what the archive's Nexus page lists as needed and the
/// build lacks: «На странице Nexus указано: нужен «X» — в сборке нет». A requirement the
/// analysis already names (same Nexus page) is not repeated.
fn nexus_hints(reqs: &[ModRequirement], input: &Input, matcher: &Matcher, hints: &mut Vec<InstallHint>) {
    let said: HashSet<i64> = input
        .requirements
        .iter()
        .filter_map(|r| r.url.as_deref())
        .filter_map(|u| u.split("/skyrimspecialedition/mods/").nth(1))
        .filter_map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .collect();
    for r in reqs {
        if r.mod_id.is_some_and(|id| said.contains(&id)) {
            continue;
        }
        let Some(m) = nexus_requirement_state(r, matcher) else { continue };
        let name = if r.mod_name.trim().is_empty() { format!("мод {}", r.mod_id.unwrap_or(0)) } else { r.mod_name.clone() };
        let optional = nexus_optional(r);
        let (sev, title, text) = match m.status {
            doryx_insight::ReqStatus::Missing => (
                if optional { Severity::Info } else { Severity::Warning },
                format!("Nexus: нужен «{name}»"),
                format!(
                    "На странице Nexus указано: нужен «{name}» — в сборке нет.{}",
                    if optional { " Автор пишет, что это необязательно." } else { "" }
                ),
            ),
            doryx_insight::ReqStatus::Disabled => (
                if optional { Severity::Info } else { Severity::Warning },
                format!("Nexus: «{name}» выключен"),
                format!(
                    "На странице Nexus указано: нужен «{name}» — в сборке он есть ({}), но выключен.",
                    m.mod_name.as_deref().unwrap_or("?")
                ),
            ),
            _ => continue,
        };
        let id = match r.mod_id {
            Some(i) => i.to_string(),
            None => names::item_core(&name).to_lowercase(),
        };
        let mut h = hint(format!("nexus|{id}"), "nexus", sev, Step::Needs, title, text);
        h.evidence.push("требования на странице мода (Nexus)".into());
        if !r.notes.trim().is_empty() {
            h.evidence.push(format!("примечание автора: {}", r.notes.trim().chars().take(200).collect::<String>()));
        }
        let url = match r.mod_id {
            Some(i) if !r.external => Some(doryx_nexus::mod_page_url(i, false)),
            _ => r.url.clone(),
        };
        h.action = url.map(|url| HintAction::OpenUrl { url });
        hints.push(h);
    }
}

/// Where a script type comes from in the build: (provider name, from an archive).
fn script_provider(ctx: &Ctx, ty: &str) -> Option<(String, String)> {
    let rel = format!("Scripts\\{ty}.pex");
    let shown = |name: &str| name.rsplit(['\\', '/']).next().unwrap_or(name).trim_end_matches(".pex").trim_end_matches(".PEX").to_string();
    if let Some(tree) = &ctx.tree
        && let Some(f) = tree.find_file(&rel)
    {
        return tree.winner(f, 0).map(|w| (w.name, shown(tree.file_name(f))));
    }
    let ix = ctx.index.as_ref()?;
    let fp = ix.who_provides(&rel)?;
    let o = &ix.origins()[fp.winner as usize];
    let provider = match o.kind {
        OriginKind::GameData => "Файлы игры (Data)".into(),
        OriginKind::Overwrite => "Overwrite".into(),
        OriginKind::Mod => o.name.clone(),
    };
    Some((provider, shown(&fp.path)))
}

/// Scripts' soft dependencies: shims, types nothing provides, plugins tested at run time.
fn soft_deps(input: &Input, contents: Option<&Contents>, ctx: &Ctx, hints: &mut Vec<InstallHint>) {
    let Some(c) = contents else { return };
    if c.scripts.is_empty() {
        return;
    }
    let own: HashSet<String> = c.scripts.iter().flat_map(|s| s.objects.iter().map(|o| o.to_lowercase())).collect();
    let missing_frameworks: HashSet<&str> = input
        .requirements
        .iter()
        .filter(|r| r.status != doryx_insight::ReqStatus::Ok)
        .map(|r| r.id.as_str())
        .collect();
    let mut types: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    // Scripts that test a plugin at run time (`Game.GetModByName("X.esp")`): what they call from
    // a missing mod is a guarded, optional integration.
    let testing: HashSet<String> = c
        .scripts
        .iter()
        .filter(|s| s.literals.iter().any(|l| is_plugin(l.trim()) && !l.contains(['/', '\\'])))
        .filter_map(|s| s.objects.first().map(|o| o.to_lowercase()))
        .collect();
    for s in &c.scripts {
        let from = s.objects.first().cloned().unwrap_or_default();
        for t in &s.types {
            let l = t.to_lowercase();
            if own.contains(&l) || ctx.facts.game_scripts.contains(&l) {
                continue;
            }
            let e = types.entry(l).or_insert_with(|| (t.clone(), Vec::new()));
            if !e.1.contains(&from) && e.1.len() < 3 {
                e.1.push(from.clone());
            }
        }
    }
    let all_frameworks = doryx_insight::data::frameworks_including_pending();
    let mut shims: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut absent: Vec<(String, Vec<String>)> = Vec::new();
    for (_, (ty, users)) in types {
        let fw = all_frameworks.iter().find(|f| f.owns_script(&ty));
        match script_provider(ctx, &ty) {
            Some((p, shown)) => {
                let fw_main_absent = fw.is_some_and(|f| {
                    !f.provided_by.data.is_empty() && f.provided_by.data.iter().all(|d| !matches!(ctx.build.data_file(d), Presence::Enabled(_)))
                });
                if shim_name(&p) || fw_main_absent {
                    shims.entry(p).or_default().push(shown);
                }
            }
            None => {
                if fw.is_some_and(|f| missing_frameworks.contains(f.id.as_str())) {
                    continue; // the requirement hint says it
                }
                absent.push((ty, users));
            }
        }
    }
    for (provider, tys) in shims {
        let mut h = hint(
            format!("soft-deps|shim|{provider}"),
            "soft-deps",
            Severity::Info,
            Step::Needs,
            format!("{} — через ваш переходник", tys.join(", ")),
            format!(
                "Скрипты мода вызывают {}. У вас это даёт «{provider}» — переходник, который отвечает вместо самого мода. Ничего делать не нужно.",
                tys.join(", ")
            ),
        );
        h.evidence = tys.iter().map(|t| format!("Scripts/{t}.pex ← {provider}")).collect();
        hints.push(h);
    }
    // Plugins the scripts test at run time.
    let own_plugins: HashSet<String> = input
        .plan
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|p| root_plugin(&p.dest))
        .map(|p| file_name(&p.dest).to_lowercase())
        .collect();
    let mut tested: BTreeMap<String, String> = BTreeMap::new();
    for s in &c.scripts {
        for l in &s.literals {
            let t = l.trim();
            if is_plugin(t) && !t.contains(['/', '\\']) && t.len() <= 80 {
                let low = t.to_lowercase();
                if own_plugins.contains(&low) || doryx_insight::plugin::BASE_MASTERS.contains(&low.as_str()) {
                    continue;
                }
                tested.entry(low).or_insert_with(|| t.to_string());
            }
        }
    }
    let guarded: HashSet<String> = tested.keys().cloned().collect();
    if !absent.is_empty() && ctx.tree.is_some() {
        // A missing type of a framework whose plugin the scripts test is a guarded integration.
        let is_guarded = |ty: &str, users: &[String]| {
            users.iter().any(|u| testing.contains(&u.to_lowercase()))
                || all_frameworks.iter().filter(|f| f.owns_script(ty)).any(|f| {
                    f.provided_by.data.iter().any(|d| guarded.contains(&file_name(d).to_lowercase()))
                })
        };
        let (soft, hard): (Vec<_>, Vec<_>) = absent.into_iter().partition(|(t, u)| is_guarded(t, u));
        if !hard.is_empty() {
            let names: Vec<String> = hard.iter().map(|(t, _)| t.clone()).collect();
            let mut h = hint(
                "soft-deps|missing".into(),
                "soft-deps",
                Severity::Warning,
                Step::Needs,
                format!("Скриптам не хватает: {}", names.iter().take(4).cloned().collect::<Vec<_>>().join(", ")),
                format!(
                    "Скрипты мода ссылаются на {} — в сборке их нет. Эта часть мода работать не будет, а в журнале Papyrus будут ошибки. Обычно это значит, что не стоит нужный мод (смотрите README).",
                    names.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
                ),
            );
            h.evidence = hard.iter().map(|(t, u)| format!("{} ← {}", t, u.join(", "))).collect();
            hints.push(h);
        }
        if !soft.is_empty() {
            let names: Vec<String> = soft.iter().map(|(t, _)| t.clone()).collect();
            let mut h = hint(
                "soft-deps|optional-types".into(),
                "soft-deps",
                Severity::Info,
                Step::Needs,
                "Необязательные связки без своих модов".into(),
                format!("Скрипты могут вызывать {} — только если стоит нужный мод (они это проверяют). Без него мод работает.", names.join(", ")),
            );
            h.evidence = names;
            hints.push(h);
        }
    }
    if !tested.is_empty() {
        let mut parts = Vec::new();
        let mut evidence = Vec::new();
        for name in tested.values() {
            let state = match ctx.build.plugin(name) {
                Presence::Enabled(_) => "✓",
                Presence::Disabled(_) => "— выключен",
                Presence::Missing => "— нет",
                Presence::Unknown => "— ?",
            };
            parts.push(format!("{name} {state}"));
            evidence.push(format!("Game.GetModByName(\"{name}\")"));
        }
        let mut h = hint(
            "soft-deps|plugins".into(),
            "soft-deps",
            Severity::Info,
            Step::Needs,
            format!("Необязательные связки: {}", count(parts.len(), ["плагин", "плагина", "плагинов"])),
            format!("Скрипты проверяют в игре: {}. Без них мод работает, с ними — включает свои связки.", parts.join(", ")),
        );
        h.evidence = evidence;
        hints.push(h);
    }
}

/// README units: requirements / optional / conflicts (matched to the build), how to start,
/// before uninstalling, coming from an old version, load order, a new game.
fn readme_hints(docs: &[Doc], hints: &mut Vec<InstallHint>) {
    for d in docs {
        let src = if d.path == ".meta" { "описание файла на Nexus".to_string() } else { d.path.clone() };
        let open = |line: usize| Some(HintAction::OpenReadme { doc: d.path.clone(), line });
        let reqs: Vec<(&readme::Section, &readme::Item)> = d.of(Category::Requirements).flat_map(|s| s.items.iter().map(move |i| (s, i))).collect();
        if let Some((first, _)) = reqs.first() {
            let missing: Vec<&readme::Item> = reqs.iter().map(|(_, i)| *i).filter(|i| i.matched.status == doryx_insight::ReqStatus::Missing).collect();
            let disabled: Vec<&readme::Item> = reqs.iter().map(|(_, i)| *i).filter(|i| i.matched.status == doryx_insight::ReqStatus::Disabled).collect();
            let old: Vec<&readme::Item> = reqs.iter().map(|(_, i)| *i).filter(|i| i.too_old.is_some()).collect();
            // Names DXMod could not place (another name in the build, a description): not «нет».
            let unsure: Vec<&readme::Item> = reqs.iter().map(|(_, i)| *i).filter(|i| i.matched.status == doryx_insight::ReqStatus::Unknown).collect();
            let names = |v: &[&readme::Item]| v.iter().map(|i| names::item_core(&i.text)).collect::<Vec<_>>();
            let total = reqs.len();
            let (sev, title, text) = if missing.is_empty() && disabled.is_empty() && old.is_empty() && !unsure.is_empty() {
                let found: Vec<String> = names(&reqs.iter().map(|(_, i)| *i).filter(|i| i.matched.status == doryx_insight::ReqStatus::Ok).collect::<Vec<_>>());
                let have = if found.is_empty() { String::new() } else { format!(" Есть: {}.", found.join(", ")) };
                (
                    Severity::Info,
                    format!("README: {} — проверьте {}", count(total, ["требование", "требования", "требований"]), names(&unsure).join(", ")),
                    format!(
                        "Автор перечислил, что нужно моду.{have} Не нашёл по именам: {} — проверьте сами, README мог назвать мод иначе.",
                        names(&unsure).join(", ")
                    ),
                )
            } else if missing.is_empty() && disabled.is_empty() && old.is_empty() {
                let shims: Vec<String> = reqs.iter().filter(|(_, i)| i.shim).map(|(_, i)| names::item_core(&i.text)).collect();
                let shim_note = if shims.is_empty() { String::new() } else { format!(" ({} — через переходник)", shims.join(", ")) };
                (
                    Severity::Info,
                    format!("README: {} — всё есть", count(total, ["требование", "требования", "требований"])),
                    format!(
                        "Автор перечислил, что нужно моду: {}. Всё это у вас стоит{shim_note}.",
                        names(&reqs.iter().map(|(_, i)| *i).collect::<Vec<_>>()).join(", ")
                    ),
                )
            } else {
                let mut parts = Vec::new();
                if !missing.is_empty() {
                    parts.push(format!("нет {}", names(&missing).join(", ")));
                }
                if !disabled.is_empty() {
                    parts.push(format!("выключены {}", names(&disabled).join(", ")));
                }
                for i in &old {
                    parts.push(format!("{} — у вас {}, нужна {}+", names::item_core(&i.text), i.too_old.as_deref().unwrap_or("?"), i.min_version.as_deref().unwrap_or("?")));
                }
                if !unsure.is_empty() {
                    parts.push(format!("не нашёл по именам {}", names(&unsure).join(", ")));
                }
                (
                    Severity::Warning,
                    format!("README: {}", parts.join("; ")),
                    format!(
                        "По README моду нужно {} пунктов; в сборке: {}. DXMod сверяет по именам, поэтому проверьте сами — README мог назвать мод иначе.",
                        total,
                        parts.join("; ")
                    ),
                )
            };
            let mut h = hint("readme|requirements".into(), "readme", sev, Step::Needs, title, text);
            h.evidence.push(format!("{src}:{}", first.line));
            h.evidence.extend(reqs.iter().map(|(_, i)| match (&i.matched.mod_name, i.matched.status) {
                (Some(m), _) => format!("{} → «{m}»", i.text.trim()),
                (None, doryx_insight::ReqStatus::Ok) => format!("{} → есть", i.text.trim()),
                (None, doryx_insight::ReqStatus::Unknown) => format!("{} → не найден по имени", i.text.trim()),
                (None, _) => format!("{} → нет в сборке", i.text.trim()),
            }));
            h.action = open(first.line);
            hints.push(h);
        }
        let opts: Vec<(&readme::Section, &readme::Item)> = d.of(Category::Optional).flat_map(|s| s.items.iter().map(move |i| (s, i))).collect();
        if let Some((first, _)) = opts.first() {
            let parts: Vec<String> = opts
                .iter()
                .map(|(_, i)| {
                    let n = names::item_core(&i.text);
                    match i.matched.status {
                        doryx_insight::ReqStatus::Ok => format!("{n} ✓"),
                        doryx_insight::ReqStatus::Disabled => format!("{n} — выключен"),
                        doryx_insight::ReqStatus::Unknown => format!("{n} — не нашёл по имени"),
                        _ => format!("{n} — нет"),
                    }
                })
                .collect();
            let mut h = hint(
                "readme|optional".into(),
                "readme",
                Severity::Info,
                Step::Needs,
                format!("README: {} по желанию", count(parts.len(), ["мод", "мода", "модов"])),
                format!("Необязательно (по README): {}. Без них мод работает.", parts.join(", ")),
            );
            h.evidence.push(format!("{src}:{}", first.line));
            h.action = open(first.line);
            hints.push(h);
        }
        let conf: Vec<(&readme::Section, &readme::Item)> = d.of(Category::Conflicts).flat_map(|s| s.items.iter().map(move |i| (s, i))).collect();
        if let Some((first, _)) = conf.first() {
            let present: Vec<&readme::Item> = conf.iter().map(|(_, i)| *i).filter(|i| matches!(i.matched.status, doryx_insight::ReqStatus::Ok | doryx_insight::ReqStatus::Disabled)).collect();
            let all: Vec<String> = conf.iter().map(|(_, i)| names::item_core(&i.text)).collect();
            let (sev, title, text) = if present.is_empty() {
                (
                    Severity::Info,
                    format!("README: конфликт с {} — его нет", all.join(", ")),
                    format!("Автор просит не ставить мод вместе с {}. В вашей сборке этого нет.", all.join(", ")),
                )
            } else {
                let p: Vec<String> = present.iter().map(|i| format!("{} («{}»)", names::item_core(&i.text), i.matched.mod_name.as_deref().unwrap_or("?"))).collect();
                (
                    Severity::Warning,
                    format!("README: несовместим с {}", p.join(", ")),
                    format!("Автор просит не ставить мод вместе с {} — а у вас это стоит. Выберите что-то одно.", p.join(", ")),
                )
            };
            let mut h = hint("readme|conflicts".into(), "readme", sev, Step::Needs, title, text);
            h.evidence.push(format!("{src}:{}", first.line));
            h.action = open(first.line);
            hints.push(h);
        }
        let mut new_game_done = false;
        for (cat, key, step, title) in [
            (Category::Start, "start", Step::After, "Как начать (из README)"),
            (Category::Uninstall, "uninstall", Step::After, "Перед удалением (из README)"),
            (Category::Update, "update", Step::Place, "Обновление (из README)"),
            (Category::LoadOrder, "load-order", Step::Place, "Порядок загрузки (из README)"),
        ] {
            let Some(s) = d.of(cat).next() else { continue };
            let lines: Vec<String> = d.of(cat).flat_map(|s| s.lines.iter().take(6).cloned()).take(8).collect();
            if lines.is_empty() {
                continue;
            }
            let ng: Vec<&String> = lines.iter().filter(|l| readme::is_new_game(l)).collect();
            if cat == Category::Update && !ng.is_empty() && !new_game_done {
                new_game_done = true;
                let mut h = hint(
                    "new-game|readme".into(),
                    "new-game",
                    Severity::Warning,
                    Step::After,
                    "README: новая игра или чистое сохранение".into(),
                    format!("Автор пишет про новую игру (по-английски, как в README): «{}»", ng[0]),
                );
                h.evidence.push(format!("{src}:{}", s.line));
                h.action = open(s.line);
                hints.push(h);
            }
            let mut h = hint(
                format!("readme|{key}"),
                "readme",
                Severity::Tip,
                step,
                title.into(),
                format!("{} (строки README как есть): {}", title.trim_end_matches(" (из README)"), lines.join(" / ")),
            );
            h.evidence.push(format!("{src}:{}", s.line));
            h.action = open(s.line);
            hints.push(h);
        }
    }
}

/// Learned name / section (§1.8) as suggestions with `naming` hints.
fn naming_hints(input: &Input, contents: Option<&Contents>, ctx: &Ctx, sug: &mut Suggestions, hints: &mut Vec<InstallHint>) {
    let a = &input.analysis;
    // What the new mod needs (framework ids): requirements, masters, script types.
    let mut needs: Vec<String> = Vec::new();
    let fw = doryx_insight::data::frameworks();
    let mut push = |id: &str| {
        if !needs.iter().any(|n| n == id) {
            needs.push(id.to_string());
        }
    };
    for r in &input.requirements {
        match r.id.strip_prefix("master:") {
            Some(m) => {
                if let Some(f) = fw.iter().find(|f| f.provided_by.data.iter().any(|d| d.eq_ignore_ascii_case(m))) {
                    push(&f.id);
                }
            }
            None => push(&r.id),
        }
    }
    if let Some(c) = contents {
        for s in &c.scripts {
            for t in &s.types {
                if let Some(f) = fw.iter().find(|f| f.owns_script(t)) {
                    push(&f.id);
                }
            }
        }
        for p in c.plugins.values() {
            for m in &p.masters {
                if let Some(f) = fw.iter().find(|f| f.provided_by.data.iter().any(|d| d.eq_ignore_ascii_case(m))) {
                    push(&f.id);
                }
            }
        }
    }
    let learned = needs.iter().find_map(|id| names::section_by_dependency(&ctx.facts.list, id).map(|s| (id.clone(), s)));
    let category = a_category(input);
    let target_section = learned
        .as_ref()
        .map(|(_, s)| s.0.clone())
        .or_else(|| input.section.as_ref().filter(|s| s.exists).map(|s| s.section.clone()));
    let prefix = target_section.as_deref().and_then(|s| names::learned_prefix(&ctx.facts.list, s, &category));
    let clean = names::clean_name(&a.suggested_name);
    let proposed = match &prefix {
        Some(p) if names::owner_prefix(&clean).is_none() => format!("{p} - {clean}"),
        _ => clean.clone(),
    };
    let taken = ctx.facts.mod_state(&proposed).is_some();
    if proposed != a.suggested_name && !taken && !proposed.trim().is_empty() {
        let text = match (&prefix, &target_section) {
            (Some(p), Some(s)) => {
                let (total, prefixed, _) = names::section_prefixes(&ctx.facts.list, s);
                format!("Ваши моды в разделе «{s}» называются «{p} - …» ({prefixed} из {total} с приставками). Предлагаю так же, без версии в имени.")
            }
            _ => "Без номера версии и пометок вроде WIP: так имя папки не изменится при следующем обновлении.".to_string(),
        };
        let mut h = hint("naming|name".into(), "naming", Severity::Tip, Step::Place, format!("Имя «{proposed}»"), text);
        h.evidence.push(format!("было: {}", a.suggested_name));
        h.action = Some(HintAction::SetName { name: proposed.clone() });
        hints.push(h);
        sug.name = Some(proposed);
    }
    if let Some((id, (section, n, total))) = learned {
        let fw_name = doryx_insight::data::framework(&id).map_or(id.clone(), |f| f.name.clone());
        let auto = input.section.as_ref().map(|s| s.section.clone()).filter(|s| !s.eq_ignore_ascii_case(&section));
        let mut h = hint(
            "naming|section".into(),
            "naming",
            Severity::Tip,
            Step::Place,
            format!("Раздел «{section}»"),
            format!(
                "Мод работает через {fw_name} — у вас такие моды лежат в «{section}» ({n} из {total}){}.",
                auto.as_deref().map(|a| format!(", а не в «{a}»")).unwrap_or_default()
            ),
        );
        h.evidence.push(format!("модов с {fw_name}: {total}, из них в «{section}»: {n}"));
        h.action = Some(HintAction::SetSection { section: section.clone() });
        hints.push(h);
        sug.section = Some(section);
    }
}

fn a_category(input: &Input) -> String {
    input.section.as_ref().map(|s| s.category.clone()).unwrap_or_default()
}

/// Files the new mod shares with installed mods, and who wins.
fn file_conflicts(input: &Input, ctx: &Ctx, d: &Derived, sug: &Suggestions, hints: &mut Vec<InstallHint>) {
    let (Some(plan), Some(ix)) = (input.plan.as_deref(), ctx.index.as_ref()) else { return };
    // Where the new mod goes: the replaced mod's place, the end of its section, or the end.
    let target: usize = match d.existing.as_deref().filter(|_| d.replacing) {
        Some(e) => ctx.facts.mod_state(e).map_or(usize::MAX, |s| s.0 as usize),
        None => {
            let section = sug.section.clone().or_else(|| input.section.as_ref().filter(|s| s.exists).map(|s| s.section.clone()));
            match section.and_then(|s| ctx.list.iter().position(|(n, sep)| *sep && doryx_insight::section_display(n).eq_ignore_ascii_case(&s))) {
                Some(at) => ctx.list.iter().skip(at + 1).position(|(_, sep)| *sep).map_or(ctx.list.len(), |p| at + 1 + p),
                None => usize::MAX,
            }
        }
    };
    let skip = d.existing.as_deref().map(|e| fold_case(e).into_owned());
    let mut by_mod: BTreeMap<String, (usize, usize, bool)> = BTreeMap::new();
    let mut total = 0usize;
    for p in plan {
        if is_root_dest(&p.dest) || p.dest.eq_ignore_ascii_case("meta.ini") {
            continue;
        }
        let rel = p.dest.replace('/', "\\");
        let Some(fp) = ix.who_provides(&rel) else { continue };
        let important = is_plugin(&p.dest) || skse_dll(&p.dest) || script(&p.dest);
        let mut hit = false;
        for o in std::iter::once(fp.winner).chain(fp.losers.iter().copied()) {
            let origin = &ix.origins()[o as usize];
            if origin.kind != OriginKind::Mod || skip.as_deref() == Some(fold_case(&origin.name).as_ref()) {
                continue;
            }
            hit = true;
            let pri = ctx.facts.mod_state(&origin.name).map_or(0, |s| s.0 as usize);
            let e = by_mod.entry(origin.name.clone()).or_insert((0, pri, false));
            e.0 += 1;
            e.2 |= important;
        }
        if hit {
            total += 1;
        }
    }
    if by_mod.is_empty() {
        let n = plan.iter().filter(|p| !is_root_dest(&p.dest)).count();
        hints.push(hint(
            "file-conflicts|none".into(),
            "file-conflicts",
            Severity::Info,
            Step::Overrides,
            "Ни один файл не перекрывает другие моды".into(),
            format!("Все {} мода новые: ни один не совпадает с файлами включённых модов.", count(n, ["файл", "файла", "файлов"])),
        ));
        return;
    }
    let mut rows: Vec<(String, usize, usize, bool)> = by_mod.into_iter().map(|(n, (c, p, i))| (n, c, p, i)).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (name, n, pri, important) in rows.iter().take(8) {
        let loses = *pri > target;
        let (sev, title, text) = if loses {
            (
                if *important { Severity::Warning } else { Severity::Info },
                format!("«{name}» перекроет {}", count(*n, ["файл", "файла", "файлов"])),
                format!(
                    "{} мода есть и в «{name}». Он стоит ниже в списке и победит: в игре останутся его версии{}.",
                    capitalize(&count(*n, ["файл", "файла", "файлов"])),
                    if *important { " (среди них плагин, DLL или скрипт)" } else { "" }
                ),
            )
        } else {
            (
                Severity::Info,
                format!("Перекроет {} «{name}»", count(*n, ["файл", "файла", "файлов"])),
                format!(
                    "{} уже есть в «{name}». Новый мод встанет ниже и победит: в игре будут его версии.",
                    capitalize(&count(*n, ["файл", "файла", "файлов"]))
                ),
            )
        };
        let mut h = hint(format!("file-conflicts|{name}"), "file-conflicts", sev, Step::Overrides, title, text);
        h.evidence.push(format!("совпадающих файлов: {n}"));
        hints.push(h);
    }
    if rows.len() > 8 {
        hints.push(hint(
            "file-conflicts|more".into(),
            "file-conflicts",
            Severity::Info,
            Step::Overrides,
            format!("И ещё {} с общими файлами", count(rows.len() - 8, ["мод", "мода", "модов"])),
            format!("Всего общих файлов с другими модами: {total}. Подробно — во вкладке «Конфликты» после установки."),
        ));
    }
}

/// Pandora / BodySlide / LOD / Synthesis after the install.
fn regen_hints(plan: &[Planned], contents: Option<&Contents>, docs: &[Doc], ctx: &Ctx, d: &Derived, hints: &mut Vec<InstallHint>) {
    let mut tools: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for p in plan {
        let folded = p.dest.to_lowercase().replace('/', "\\");
        let name = file_name(&folded);
        if doryx_insight::regen::patch_path(&folded).is_some()
            || (folded.starts_with("meshes\\") && name.starts_with("fnis_") && name.ends_with("_list.txt"))
        {
            tools.entry("pandora").or_default().push(p.dest.clone());
        }
        if folded.starts_with("calientetools\\bodyslide\\slidersets\\") && name.ends_with(".osp") {
            tools.entry("bodyslide").or_default().push(p.dest.clone());
        }
    }
    if let Some(c) = contents {
        for (name, s) in &c.plugins {
            if s.land > 0 || s.exterior_refs >= 10 {
                tools.entry("lod").or_default().push(format!("{name}: {} внешних объектов, {} LAND", s.exterior_refs, s.land));
            }
        }
    }
    for doc in docs {
        for s in doc.of(Category::Rebuild) {
            let t = s.lines.join(" ").to_lowercase();
            let tool = if t.contains("pandora") || t.contains("nemesis") || t.contains("fnis") || t.contains("behavio") || t.contains("поведени") {
                "pandora"
            } else if t.contains("bodyslide") || t.contains("body slide") {
                "bodyslide"
            } else if t.contains("dyndolod") || t.contains("xlodgen") || t.contains("texgen") {
                "lod"
            } else if t.contains("synthesis") {
                "synthesis"
            } else {
                continue;
            };
            tools.entry(tool).or_default().push(format!("{}:{}", doc.path, s.line));
        }
    }
    if ctx.synthesis && !d.new_full.is_empty() || ctx.synthesis && !d.new_light.is_empty() {
        tools.entry("synthesis").or_default().push(format!("новые плагины: {}", d.new_full.iter().chain(&d.new_light).cloned().collect::<Vec<_>>().join(", ")));
    }
    for (tool, evidence) in tools {
        let (sev, title, text) = match tool {
            "pandora" => (Severity::Warning, "После установки — Pandora", "В моде есть анимации поведения (патч Pandora / Nemesis / FNIS): после установки запустите Pandora, иначе анимации не заиграют.".to_string()),
            "bodyslide" => {
                let n = evidence.len();
                (Severity::Warning, "После установки — BodySlide", format!("Мод добавляет {}: соберите {} в BodySlide, иначе тело и броня будут без ваших форм.", count(n, ["проект BodySlide", "проекта BodySlide", "проектов BodySlide"]), if n == 1 { "его" } else { "их" }))
            }
            "lod" => (Severity::Warning, "LOD устареет", "Мод ставит объекты или землю в открытый мир: LOD (DynDOLOD / xLODGen) устареет, пересоберите его.".to_string()),
            _ => (Severity::Info, "Synthesis: пересоберите патч", "В сборке есть патч Synthesis: после установки плагина пересоберите его, чтобы он учёл новый мод.".to_string()),
        };
        let mut h = hint(format!("regen|{tool}"), "regen", sev, Step::Rebuild, title.to_string(), text);
        h.evidence = evidence.into_iter().take(5).collect();
        h.action = Some(HintAction::Regen { tool });
        hints.push(h);
    }
}

/// Russian text inside: plugin text, MCM translations, string files, the archive name.
fn language_of(plan: &[Planned], files: &[(String, u64)], contents: Option<&Contents>, archive: &str) -> Option<&'static str> {
    let dests: Vec<String> = if plan.is_empty() { files.iter().map(|(p, _)| p.to_lowercase()) .collect() } else { plan.iter().map(|p| p.dest.to_lowercase()).collect() };
    let has = |f: &dyn Fn(&str) -> bool| dests.iter().any(|d| f(d));
    let mcm_ru = has(&|d| d.contains("interface/translations/") && d.ends_with("_russian.txt"));
    let mcm_en = has(&|d| d.contains("interface/translations/") && d.ends_with("_english.txt"));
    let strings_ru = has(&|d| d.starts_with("strings/") && d.contains("_russian."));
    let plugin_lang: Vec<&'static str> = contents.map(|c| c.plugins.values().filter_map(PluginScan::language).collect()).unwrap_or_default();
    let plugin_ru = plugin_lang.contains(&"ru");
    let plugin_partial = plugin_lang.contains(&"ru-partial");
    let plugin_en = plugin_lang.contains(&"en");
    if plugin_ru || strings_ru || (doryx_install::archive::layout::is_translation_name(archive) && (mcm_ru || plugin_partial)) {
        return Some("ru");
    }
    if mcm_ru || plugin_partial {
        return Some("ru-partial");
    }
    if plugin_en || mcm_en {
        return Some("en");
    }
    None
}

/// The experienced user's one-liner.
fn summary(hints: &[InstallHint], slots: &InstallSlots, d: &Derived, docs: &[Doc]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let crit = hints.iter().filter(|h| h.severity == Severity::Critical).count();
    if crit > 0 {
        parts.push(format!("⚠ {}", count(crit, ["критично", "критично", "критично"])));
    }
    if !slots.new_full.is_empty() {
        parts.push(format!("Слоты {} → {}/{}", slots.full_before, slots.full_after, slots.max_full));
    }
    if let Some(e) = &d.existing {
        parts.push(format!("обновление «{e}»"));
    }
    if let Some(v) = &d.version {
        parts.push(format!("версия {}", v.chosen.version));
    }
    let tools: Vec<&str> = hints
        .iter()
        .filter_map(|h| match &h.action {
            Some(HintAction::Regen { tool }) => Some(match *tool {
                "pandora" => "Pandora",
                "bodyslide" => "BodySlide",
                "lod" => "LOD",
                _ => "Synthesis",
            }),
            _ => None,
        })
        .collect();
    if !tools.is_empty() {
        parts.push(tools.join(", "));
    }
    let req = docs.iter().flat_map(|doc| doc.of(Category::Requirements).flat_map(|s| s.items.iter())).collect::<Vec<_>>();
    let conf = docs.iter().flat_map(|doc| doc.of(Category::Conflicts).flat_map(|s| s.items.iter())).collect::<Vec<_>>();
    if !req.is_empty() || !conf.is_empty() {
        let ok = |i: &&readme::Item| i.matched.status == doryx_insight::ReqStatus::Ok && i.too_old.is_none();
        let mut r = Vec::new();
        if !req.is_empty() {
            let unsure = |i: &&readme::Item| i.matched.status == doryx_insight::ReqStatus::Unknown && i.too_old.is_none();
            let mark = if req.iter().all(ok) {
                "✓"
            } else if req.iter().all(|i| ok(i) || unsure(i)) {
                "?"
            } else {
                "!"
            };
            r.push(format!("{} {mark}", count(req.len(), ["требование", "требования", "требований"])));
        }
        if !conf.is_empty() {
            let clean = !conf.iter().any(|i| matches!(i.matched.status, doryx_insight::ReqStatus::Ok | doryx_insight::ReqStatus::Disabled));
            r.push(format!("{} {}", count(conf.len(), ["конфликт", "конфликта", "конфликтов"]), if clean { "✓" } else { "!" }));
        }
        parts.push(format!("README: {}", r.join(", ")));
    }
    if hints.iter().any(|h| h.id.starts_with("soft-deps|shim")) {
        parts.push("через переходник".into());
    }
    match d.language {
        Some("ru") => parts.push("RU".into()),
        Some("ru-partial") => parts.push("RU частично".into()),
        Some(_) => parts.push("EN".into()),
        None => {}
    }
    if d.wip {
        parts.push("WIP".into());
    }
    if parts.is_empty() { "Замечаний нет".into() } else { parts.join(" · ") }
}

// ------------------------------------------------------------------------------ FOMOD options

/// What an option's files are judged with.
pub(crate) struct OptionEnv<'a> {
    /// Folded plugin name → (active, providing mod).
    pub plugins: &'a HashMap<String, (bool, Option<String>)>,
    /// Lower-case file names of every plugin in the installer (masters it provides itself).
    pub own_plugins: HashSet<String>,
    pub runtime: Option<skse::Runtime>,
    pub game_version: Option<String>,
    /// Reading files of this source is cheap (random access or extracted).
    pub read_ok: bool,
}

/// What DXMod says about one FOMOD option: its badges and its tick recommendation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OptionJudgement {
    /// `FomodOption.hints`.
    pub hints: Vec<OptionHint>,
    /// `FomodOption.pick`: the Russian reason to tick the option ([`super::autotick`]).
    pub pick: Option<String>,
}

/// The hints of one option (`FomodOption.hints`): a plugin with a missing / disabled master or a
/// DLL that will not load (critical), a patch whose masters are all installed (tip), a Russian
/// translation (info). Never disables the option.
pub(crate) fn option_hints(src: &dyn ModSource, plan: &doryx_install::plan::InstallPlan, env: &OptionEnv) -> Vec<OptionHint> {
    judge_option(src, plan, env, "").hints
}

/// [`option_hints`] plus `FomodOption.pick` («Умные патчи» stage C, smart-patches-design.md §3),
/// from the same reads. The option is a patch for the build's mods when:
/// - every root plugin of the option was read and has external masters (neither base game nor a
///   plugin the installer ships itself), and all of them are active (else a critical badge);
/// - those masters come from ≥ 2 mods (distinct providing mods; a plugin loose in `Data` counts
///   by its own name), or from 1 and the option name or a plugin name says «patch» / «патч»;
/// - the option has no critical badge (also a DLL that will not load);
/// - none of its plugins is in the build already (a plugin of that name in the plugin list,
///   active or not): ticking it would install a duplicate.
///
/// Nothing is judged when the source is not cheap to read (`read_ok`), as for the badges.
pub(crate) fn judge_option(src: &dyn ModSource, plan: &doryx_install::plan::InstallPlan, env: &OptionEnv, option_name: &str) -> OptionJudgement {
    let mut out = Vec::new();
    let files = plan.resolved();
    let plugins: Vec<_> = files.iter().filter(|f| root_plugin(&f.dest)).collect();
    let dlls: Vec<_> = files.iter().filter(|f| skse_dll(&f.dest)).collect();
    // The pick's evidence: readable names of the mods behind the active external masters
    // (distinct, in master order), and whether every root plugin was read and has such a master.
    let mut providers: Vec<String> = Vec::new();
    let mut patch_like = env.read_ok && !plugins.is_empty();
    if env.read_ok && (!plugins.is_empty() || !dlls.is_empty()) {
        let sizes: HashMap<String, u64> = src.files().iter().map(|e| (doryx_install::source::norm(&e.path), e.size)).collect();
        let size_ok = |s: &str, max: u64| sizes.get(&doryx_install::source::norm(s)).is_some_and(|&n| n <= max);
        let wanted: Vec<&str> = plugins
            .iter()
            .filter(|f| size_ok(&f.source, MAX_PLUGIN))
            .map(|f| f.source.as_str())
            .chain(dlls.iter().filter(|f| size_ok(&f.source, doryx_insight::files::MAX_DLL_BYTES)).map(|f| f.source.as_str()))
            .collect();
        let got: HashMap<String, Vec<u8>> = wanted
            .iter()
            .zip(src.read_many(&wanted))
            .filter_map(|(p, r)| r.ok().map(|d| (doryx_install::source::norm(p), d)))
            .collect();
        let base: HashSet<&str> = doryx_insight::plugin::BASE_MASTERS.iter().copied().collect();
        for f in &plugins {
            let name = file_name(&f.dest).to_string();
            let Some(data) = got.get(&doryx_install::source::norm(&f.source)) else {
                patch_like = false;
                continue;
            };
            let Ok(masters) = doryx_insight::plugin::masters(&name, data) else {
                patch_like = false;
                continue;
            };
            let mut extra: Vec<String> = Vec::new();
            let mut external = 0usize;
            for m in &masters {
                let l = m.to_lowercase();
                if base.contains(l.as_str()) || env.own_plugins.contains(&l) {
                    continue;
                }
                external += 1;
                match env.plugins.get(fold_case(m).as_ref()).cloned() {
                    None => {
                        out.push(OptionHint {
                            severity: "critical".into(),
                            text: format!("нет мастера: {m}"),
                            detail: format!(
                                "Вариант ставит «{name}», а ему нужен «{m}» — его в сборке нет. С этим вариантом игра не запустится: не выбирайте его или сначала установите «{m}»."
                            ),
                        });
                    }
                    Some((false, owner)) => {
                        out.push(OptionHint {
                            severity: "critical".into(),
                            text: format!("мастер выключен: {m}"),
                            detail: format!(
                                "Вариант ставит «{name}», ему нужен «{m}»{} — он выключен. Включите его или не выбирайте этот вариант, иначе игра не запустится.",
                                owner.map(|o| format!(" (мод «{o}»)")).unwrap_or_default()
                            ),
                        });
                    }
                    Some((true, owner)) => {
                        let who = owner.unwrap_or_else(|| m.clone());
                        if !providers.contains(&who) {
                            providers.push(who.clone());
                        }
                        extra.push(who);
                    }
                }
            }
            if external == 0 {
                patch_like = false;
            }
            if !extra.is_empty() && !out.iter().any(|h| h.severity == "critical") {
                extra.dedup();
                out.push(OptionHint {
                    severity: "tip".into(),
                    text: format!("для ваших: {}", extra.join(", ")),
                    detail: format!("Это патч для модов, которые у вас стоят ({}): «{name}» их связывает — отметьте вариант.", extra.join(", ")),
                });
            }
        }
        if let Some(rt) = env.runtime {
            for f in &dlls {
                let Some(data) = got.get(&doryx_install::source::norm(&f.source)) else { continue };
                if let Ok(pe) = skse::parse_pe(data)
                    && (pe.is_skse_plugin() || !pe.x64)
                    && let Some(r) = skse::load_verdict(&pe, &rt)
                {
                    let game = env.game_version.clone().unwrap_or_else(|| skse::unpack(rt.game));
                    out.push(OptionHint {
                        severity: "critical".into(),
                        text: format!("DLL не для {game}"),
                        detail: format!("«{}» не загрузится на вашей игре {game}: {}.", file_name(&f.dest), r.text),
                    });
                }
            }
        }
    }
    if files.iter().any(|f| {
        let l = f.dest.to_lowercase();
        (l.contains("interface/translations/") && l.ends_with("_russian.txt")) || (l.starts_with("strings/") && l.contains("_russian."))
    }) {
        out.push(OptionHint { severity: "info".into(), text: "русский перевод".into(), detail: "Вариант ставит русский перевод текста.".into() });
    }
    let named = super::autotick::patch_word(option_name) || plugins.iter().any(|f| super::autotick::patch_word(file_name(&f.dest)));
    let in_build = plugins.iter().any(|f| env.plugins.contains_key(fold_case(file_name(&f.dest)).as_ref()));
    let critical = out.iter().any(|h| h.severity == "critical");
    let enough = providers.len() >= 2 || (providers.len() == 1 && named);
    let pick = (patch_like && enough && !critical && !in_build).then(|| super::autotick::pick_reason(&providers));
    OptionJudgement { hints: out, pick }
}

