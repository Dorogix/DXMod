//! Build-level facts of «Помощник установки», cached per session list generation: every mod's
//! «same mod» evidence (root plugins, SKSE DLLs, loose scripts; per-folder cache by stamps),
//! the README name matcher's mod list, the list with sections and framework needs (learned
//! section / prefix rules), the game's own script names, and the ESL candidates of the build
//! (`check_light_eligibility`, cached by size + mtime; slow when cold, so built on demand).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use doryx_core::text::fold_case;
use doryx_core::{ModKind, PluginList};
use doryx_insight::names::{ListMod, ModRef};
use doryx_install::archive::ExistingMod;
use rayon::prelude::*;

use crate::error::AppResult;
use crate::state::{Core, lock};

/// ESL candidates of the build: (plugin, `flag` / `flag-1.71`).
pub(crate) type EslList = Arc<Vec<(String, &'static str)>>;

/// A mod folder's «same mod» evidence and the stamps it was read with.
#[derive(Debug, Clone, Default)]
pub(crate) struct FolderFacts {
    stamp: (u64, u64, u64),
    plugins: Vec<String>,
    dlls: Vec<String>,
    scripts: Vec<String>,
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

/// A child folder of `dir` by name, any case.
fn child_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

fn names_with(dir: Option<&Path>, exts: &[&str]) -> Vec<String> {
    let Some(dir) = dir else { return Vec::new() };
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().to_lowercase())
        .filter(|n| exts.iter().any(|x| n.ends_with(x)))
        .collect();
    v.sort();
    v
}

/// Reads (or reuses) the evidence of one mod folder.
fn folder_facts(dir: &Path, cached: Option<&FolderFacts>) -> FolderFacts {
    let scripts_dir = child_dir(dir, "scripts");
    let plugins_dir = child_dir(dir, "skse").and_then(|s| child_dir(&s, "plugins"));
    let stamp = (
        mtime(dir),
        scripts_dir.as_deref().map_or(0, mtime),
        plugins_dir.as_deref().map_or(0, mtime),
    );
    if let Some(c) = cached
        && c.stamp == stamp
    {
        return c.clone();
    }
    FolderFacts {
        stamp,
        plugins: names_with(Some(dir), &[".esp", ".esm", ".esl"]),
        dlls: names_with(plugins_dir.as_deref(), &[".dll"]),
        scripts: names_with(scripts_dir.as_deref(), &[".pex"]),
    }
}

/// The build as the helper sees it (one list generation).
pub(crate) struct BuildFacts {
    pub session: u64,
    pub generation: u64,
    /// Regular mods with evidence, list order.
    pub mods: Vec<ExistingMod>,
    /// For the README matcher.
    pub refs: Vec<ModRef>,
    /// With sections and framework needs (learned rules).
    pub list: Vec<ListMod>,
    /// Folded mod name → (priority, enabled, `meta.ini` version).
    pub by_name: HashMap<String, (u32, bool, Option<String>)>,
    /// Lower-case object names of the game's own scripts (its BSAs and loose Data scripts).
    pub game_scripts: Arc<HashSet<String>>,
    pub build_ms: f64,
}

impl BuildFacts {
    /// Priority, enabled flag and version of a mod.
    pub fn mod_state(&self, name: &str) -> Option<&(u32, bool, Option<String>)> {
        self.by_name.get(fold_case(name).as_ref())
    }
}

/// Framework ids of the plugins of the table (`OStim.esp` → `ostim`), lower case.
fn framework_plugins() -> HashMap<String, String> {
    let mut m = HashMap::new();
    for fw in doryx_insight::data::frameworks() {
        for d in &fw.provided_by.data {
            if doryx_insight::plugin::is_plugin_name(d) && !d.contains(['/', '\\']) {
                m.insert(d.to_lowercase(), fw.id.clone());
            }
        }
    }
    m
}

/// The game's own scripts: `scripts\*.pex` in the BSAs of the game's Data folder and loose there.
fn game_scripts(data_dir: &Path) -> HashSet<String> {
    let mut known = HashSet::new();
    for e in std::fs::read_dir(data_dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if !n.ends_with(".bsa") {
            continue;
        }
        for p in doryx_insight::files::bsa_paths(&e.path()).unwrap_or_default() {
            let l = p.to_lowercase().replace('/', "\\");
            if let Some(stem) = l.strip_prefix("scripts\\").and_then(|s| s.strip_suffix(".pex")).filter(|s| !s.contains('\\')) {
                known.insert(stem.to_string());
            }
        }
    }
    for n in names_with(child_dir(data_dir, "scripts").as_deref(), &[".pex"]) {
        known.insert(n.trim_end_matches(".pex").to_string());
    }
    known
}

impl Core {
    /// The helper's build facts of the current list generation (built once per generation;
    /// mod folders are re-read only when their stamps changed).
    pub(crate) fn helper_facts(&self) -> AppResult<Arc<BuildFacts>> {
        let (session, generation) = self.with_session(|s| Ok((s.id, s.generation)))?;
        if let Some(f) = lock(&self.helper.facts).as_ref()
            && f.session == session
            && f.generation == generation
        {
            return Ok(f.clone());
        }
        let t = Instant::now();
        type Row = (String, PathBuf, bool, u32, Option<doryx_core::MetaIni>, Option<String>);
        let (rows, plugins, data_dir, instance_dir): (Vec<Row>, PluginList, PathBuf, PathBuf) = self.with_session(|s| {
            let mut section: Option<String> = None;
            let mut rows = Vec::new();
            for m in &s.profile.mods {
                if m.is_separator {
                    section = Some(doryx_insight::section_display(&m.name));
                    continue;
                }
                if m.kind != ModKind::Regular {
                    continue;
                }
                let Some(path) = m.path.clone() else { continue };
                rows.push((m.name.clone(), path, m.enabled, m.priority, m.meta.clone(), section.clone()));
            }
            Ok((rows, s.plugins.clone(), s.instance.game.data_dir.clone(), s.instance.dir.clone()))
        })?;
        let cache: HashMap<PathBuf, FolderFacts> = lock(&self.helper.folders).clone();
        let read: Vec<FolderFacts> = rows.par_iter().map(|r| folder_facts(&r.1, cache.get(&r.1))).collect();
        {
            let mut c = lock(&self.helper.folders);
            c.clear();
            for (r, f) in rows.iter().zip(&read) {
                c.insert(r.1.clone(), f.clone());
            }
        }
        // Framework needs: masters of each mod's plugins, plus the last preflight scan's needs.
        let fw_plugins = framework_plugins();
        let mut needs: HashMap<String, Vec<String>> = HashMap::new();
        for p in &plugins.plugins {
            for m in &p.masters {
                if let Some(id) = fw_plugins.get(&m.to_lowercase()) {
                    let e = needs.entry(fold_case(&p.origin_name).into_owned()).or_default();
                    if !e.contains(id) {
                        e.push(id.clone());
                    }
                }
            }
        }
        if let Some(scan) = crate::preflight::scan::cached_framework_needs(self, &self.paths.data_dir, &instance_dir) {
            for r in &rows {
                if let Some(ids) = scan.get(fold_case(&r.1.display().to_string()).as_ref()) {
                    let e = needs.entry(fold_case(&r.0).into_owned()).or_default();
                    for id in ids {
                        if !e.contains(id) {
                            e.push(id.clone());
                        }
                    }
                }
            }
        }
        let cached = lock(&self.helper.game_scripts).as_ref().filter(|(dir, _)| dir == &data_dir).map(|(_, set)| set.clone());
        let game_scripts = match cached {
            Some(set) => set,
            None => {
                let set = Arc::new(game_scripts(&data_dir));
                *lock(&self.helper.game_scripts) = Some((data_dir.clone(), set.clone()));
                set
            }
        };
        let mut mods = Vec::with_capacity(rows.len());
        let mut refs = Vec::with_capacity(rows.len());
        let mut list = Vec::with_capacity(rows.len());
        let mut by_name = HashMap::with_capacity(rows.len());
        for (r, f) in rows.into_iter().zip(read) {
            let (name, _, enabled, priority, meta, section) = r;
            let version = meta.as_ref().and_then(|m| m.version.clone()).filter(|v| !v.trim().is_empty());
            // The mod's Nexus page (not the raw `modid`: MO2 may have read an archive's date).
            let page = meta.as_ref().and_then(crate::nexus::meta_page_id);
            mods.push(ExistingMod {
                name: name.clone(),
                mod_id: page,
                game_name: meta.as_ref().and_then(|m| m.game_name.clone()),
                installation_file: meta.as_ref().and_then(|m| m.installation_file.clone()),
                enabled,
                plugins: f.plugins,
                dlls: f.dlls,
                scripts: f.scripts,
            });
            refs.push(ModRef { name: name.clone(), enabled, mod_id: page, version: version.clone() });
            list.push(ListMod { name: name.clone(), section, needs: needs.remove(fold_case(&name).as_ref()).unwrap_or_default() });
            by_name.insert(fold_case(&name).into_owned(), (priority, enabled, version));
        }
        let facts = Arc::new(BuildFacts {
            session,
            generation,
            mods,
            refs,
            list,
            by_name,
            game_scripts,
            build_ms: t.elapsed().as_secs_f64() * 1000.0,
        });
        // Only kept when the list did not change meanwhile.
        let current = self.with_session(|s| Ok(s.id == session && s.generation == generation)).unwrap_or(false);
        if current {
            *lock(&self.helper.facts) = Some(facts.clone());
        }
        Ok(facts)
    }

    /// ESL candidates of the build (active full plugins flaggable without renumbering), cached
    /// per list generation; `None` when not computed yet and `compute` is false. `flag` = every
    /// new object id already in 0x800–0xFFF, `flag-1.71` = some below 0x800 (HEDR 1.71).
    pub(crate) fn helper_esl_candidates(&self, compute: bool) -> AppResult<Option<EslList>> {
        let (session, generation) = self.with_session(|s| Ok((s.id, s.generation)))?;
        if let Some((s, g, v)) = lock(&self.helper.esl).as_ref()
            && *s == session
            && *g == generation
        {
            return Ok(Some(v.clone()));
        }
        if !compute {
            return Ok(None);
        }
        let mut list = self.with_session(|s| Ok(s.plugins.clone()))?;
        // Only the active full plugins count (they hold the slots).
        list.plugins.retain(|p| p.active && !p.is_light && !p.primary);
        {
            let mut cache = lock(&self.helper.light);
            list.check_light_eligibility_cached(&mut cache);
        }
        let out: Vec<(String, &'static str)> = list
            .plugins
            .iter()
            .filter(|p| p.light_eligible == Some(true))
            .map(|p| {
                let how = std::fs::metadata(&p.path)
                    .ok()
                    .filter(|m| m.len() <= doryx_insight::plugin_scan::MAX_PLUGIN_BYTES)
                    .and_then(|_| std::fs::read(&p.path).ok())
                    .map(|d| doryx_insight::plugin_scan::scan(&d))
                    .map_or("flag", |s| if s.new_below_800 > 0 { "flag-1.71" } else { "flag" });
                (p.name.clone(), how)
            })
            .collect();
        let out = Arc::new(out);
        *lock(&self.helper.esl) = Some((session, generation, out.clone()));
        Ok(Some(out))
    }
}
