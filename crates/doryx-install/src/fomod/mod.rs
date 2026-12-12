//! FOMOD engine (owner: agent "fomod"): `fomod/ModuleConfig.xml` (schema 5.0) wizard sessions.
//!
//! Semantics follow MO2's FOMOD installer (`installer_fomod`) and the ModuleConfig 5.0 XSD:
//!
//! - **Finding the installer:** a `fomod` folder at the archive root, or inside a chain of single
//!   wrapper folders (MO2's `findFomodDirectory`), case-insensitive. Paths in the XML are relative
//!   to the folder that contains `fomod/`.
//! - **Reading:** UTF-16 LE/BE (BOM or sniffed), UTF-8 (BOM or not), declared legacy code pages,
//!   and a cp1251/cp1252 guess for undeclared non-UTF-8 files. Markup errors that NMM/MO2 users
//!   never notice (bare `&`, HTML entities, stray end tags, unknown elements) are tolerated.
//! - **Steps:** `order` Ascending (default) / Descending / Explicit for steps, groups and options;
//!   `visible` conditions with And/Or nesting over file, flag, game, FOMM and script-extender
//!   dependencies. Flags are taken from the options selected on the visible steps before the
//!   current one, so going back drops later flags. As in MO2's
//!   `FomodInstallerDialog::testCondition(maxIndex, flag, value)`, the steps are searched from
//!   the latest back, the checked options of a step in display order, and the FIRST option
//!   found that sets the flag decides (equal value: true, other value: false); an unset flag
//!   matches only an empty value. A `gameDependency` is satisfied when the game version is
//!   unknown, with the warning [`GAME_VERSION_UNKNOWN`] (MO2 would fail it).
//! - **Options:** types from `typeDescriptor` (`type`, or `dependencyType` patterns); `Required`
//!   is forced on, `NotUsable` can't be picked; defaults: required + recommended, and the first
//!   usable option of a "pick exactly one" group (MO2). A group with a single option in
//!   "exactly one"/"at least one" becomes "all", "at most one" becomes "any" (MO2).
//! - **Files:** `requiredInstallFiles`, files of selected options (plus `alwaysInstall`, and
//!   `installIfUsable` when the option is not NotUsable, per the XSD), and
//!   `conditionalFileInstalls` evaluated with the final flags, ordered by (priority, document
//!   order) like MO2 so [`InstallPlan::resolved`] picks the same winners.

mod config;
mod images;
mod xml;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use serde::Serialize;

use crate::plan::{InstallPlan, PlannedFile};
use crate::source::{ModSource, SourceEntry};

use config::{Config, Ctx, FileItem, Group, ModuleImage};
pub use config::{FomodInfo, GAME_VERSION_UNKNOWN, GroupType, OptionType};

/// State of a file in the build's virtual Data folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileState {
    Active,
    Inactive,
    Missing,
}

/// What the FOMOD conditions may ask about the build.
pub trait FomodEnv {
    /// State of a file in the build's virtual Data: plugins are Active/Inactive by the profile,
    /// other files Active if present. `path` is relative to Data, any case/slashes.
    fn file_state(&self, path: &str) -> FileState;
    /// Game version like "1.6.1170.0".
    fn game_version(&self) -> Option<String>;
    /// Script extender version (SKSE), if known.
    fn script_extender_version(&self) -> Option<String> {
        None
    }
}

/// Header of the wizard (contract `FomodStep.module`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleInfo {
    pub name: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub website: Option<String>,
    /// Downscaled data URL, `None` when there is no (readable) image.
    pub image: Option<String>,
}

/// Contract `FomodOption`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub image: Option<String>,
    #[serde(rename = "type")]
    pub kind: OptionType,
    pub selected: bool,
    pub disabled: bool,
    /// «Помощник установки» (`FomodOption.hints`): judged by the option's own files; filled by
    /// the app, empty here (then left out). Never disables the option.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hints: Vec<OptionHint>,
    /// «Умные патчи» stage C (`FomodOption.pick`): the Russian reason DXMod recommends ticking
    /// this option (a patch for mods the build has); filled by the app, `None` here. Always sent
    /// (`null` = no recommendation).
    pub pick: Option<String>,
}

/// Contract `FomodOptionHint`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionHint {
    /// `critical` / `warning` / `tip` / `info`.
    pub severity: String,
    /// Russian badge text.
    pub text: String,
    /// Russian sentence for the preview pane.
    pub detail: String,
}

/// Contract `FomodGroup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupView {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: GroupType,
    pub options: Vec<OptionView>,
}

/// An item of contract `FomodStep.recommended`: the full selection DXMod proposes for a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedGroup {
    pub group_id: String,
    /// In display order.
    pub option_ids: Vec<String>,
}

/// Contract `FomodStep` without `session` (the wiring adds it, e.g. with `#[serde(flatten)]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepView {
    pub module: ModuleInfo,
    /// 0-based index among the steps shown so far.
    pub index: usize,
    pub name: String,
    pub groups: Vec<GroupView>,
    pub can_back: bool,
    /// No further visible step with the choices currently shown on this step.
    pub is_last: bool,
    /// «Умные патчи» stage C (`FomodStep.recommended`): the groups whose selection DXMod
    /// proposes to change; filled by the app from the options' `pick`, empty here. Always sent
    /// (`[]` = nothing to tick).
    pub recommended: Vec<RecommendedGroup>,
}

/// One line of the recap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub step: String,
    pub group: String,
    pub options: Vec<String>,
}

/// Contract `FomodSummary` without `session`, `files`, `plugins`, `preview` (the wiring fills
/// those from [`Wizard::plan`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub choices: Vec<Choice>,
}

/// The plan plus non-fatal problems (missing sources...), Russian.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanReport {
    pub plan: InstallPlan,
    pub warnings: Vec<String>,
}

/// A visible step the user reached.
#[derive(Debug, Clone)]
struct Visit {
    step: usize,
    /// Option types evaluated when the step was entered (flags of earlier steps + the build).
    types: Vec<Vec<OptionType>>,
    /// Shown selection; after `next` the submitted one.
    sel: Vec<Vec<bool>>,
    is_last: bool,
}

/// One FOMOD session.
#[derive(Debug, Clone)]
pub struct Wizard {
    cfg: Config,
    info: FomodInfo,
    module: ModuleInfo,
    /// Folder containing `fomod/`, original case, with a trailing `/` (or empty for the root).
    base: String,
    /// The `fomod` folder itself, e.g. `Wrapper/fomod`.
    fomod_dir: String,
    files: Vec<SourceEntry>,
    /// [`key`] of every file, parallel to `files`.
    keys: Vec<String>,
    /// [`key`] of a source path -> index in `files`.
    index: HashMap<String, usize>,
    /// [`key`] of an image file -> data URL (cache for the whole session).
    images: HashMap<String, String>,
    visits: Vec<Visit>,
    /// Last submitted selection of every step index (restored when the step is shown again).
    memory: HashMap<usize, Vec<Vec<bool>>>,
    done: bool,
}

impl Wizard {
    /// Finds fomod/ModuleConfig.xml (case-insensitive, at the archive root or inside single
    /// wrapper folders; also reads fomod/info.xml), parses it, checks `moduleDependencies`,
    /// loads the images and positions on the first visible step.
    pub fn open(src: &dyn ModSource, env: &dyn FomodEnv) -> Result<Wizard, String> {
        let files = src.files().to_vec();
        let fomod_dir =
            find_fomod_dir(&files).ok_or_else(|| "В архиве нет папки fomod с ModuleConfig.xml".to_owned())?;
        let keys: Vec<String> = files.iter().map(|f| key(&f.path)).collect();
        let mut index = HashMap::with_capacity(files.len());
        for (i, k) in keys.iter().enumerate() {
            index.insert(k.clone(), i);
        }
        let config_path = index
            .get(&key(&format!("{fomod_dir}/ModuleConfig.xml")))
            .map(|&i| files[i].path.clone())
            .ok_or_else(|| format!("В папке «{fomod_dir}» нет ModuleConfig.xml"))?;
        let bytes = src.read(&config_path).map_err(|e| format!("Не удалось прочитать {config_path}: {e}"))?;
        let root =
            xml::parse(&xml::decode(&bytes)).map_err(|e| format!("Не удалось разобрать {config_path}: {e}"))?;
        let mut cfg = Config::from_element(&root).map_err(|e| format!("Не удалось разобрать {config_path}: {e}"))?;
        if env.game_version().is_none() && cfg.uses_game_version() {
            cfg.warnings.push(GAME_VERSION_UNKNOWN.to_owned());
        }

        let mut info = FomodInfo::default();
        if let Some(&i) = index.get(&key(&format!("{fomod_dir}/info.xml"))) {
            match src.read(&files[i].path).map(|b| xml::parse(&xml::decode(&b))) {
                Ok(Ok(root)) => info = FomodInfo::from_element(&root),
                Ok(Err(e)) | Err(e) => cfg.warnings.push(format!("fomod/info.xml пропущен: {e}")),
            }
        }

        let name = if cfg.module_name.is_empty() { info.name.clone().unwrap_or_default() } else { cfg.module_name.clone() };
        if let Some(deps) = &cfg.module_deps {
            let flags = HashMap::new();
            deps.eval(&Ctx { env, flags: &flags }).map_err(|why| {
                let who = if name.is_empty() { "Этот мод".to_owned() } else { format!("Мод «{name}»") };
                format!("{who} нельзя установить в эту сборку: {why}")
            })?;
        }

        let base = fomod_dir[..fomod_dir.len() - "fomod".len()].to_owned();
        let module = ModuleInfo {
            name,
            author: info.author.clone(),
            version: info.version.clone(),
            website: info.website.clone(),
            image: None,
        };
        let mut wizard = Wizard {
            cfg,
            info,
            module,
            base,
            fomod_dir,
            files,
            keys,
            index,
            images: HashMap::new(),
            visits: Vec::new(),
            memory: HashMap::new(),
            done: false,
        };
        wizard.load_images(src);
        wizard.module.image = wizard.module_image_key().and_then(|k| wizard.images.get(&k).cloned());
        match wizard.next_visible(0, env) {
            Some(s) => wizard.enter(s, env),
            None => wizard.done = true,
        }
        Ok(wizard)
    }

    /// Name, author, version, website and image of the installer.
    pub fn module(&self) -> ModuleInfo {
        self.module.clone()
    }

    /// Everything `fomod/info.xml` says (e.g. `name` for the mod folder, `id` for Nexus).
    pub fn info(&self) -> &FomodInfo {
        &self.info
    }

    /// Non-fatal problems found while reading ModuleConfig.xml / info.xml (Russian).
    pub fn warnings(&self) -> &[String] {
        &self.cfg.warnings
    }

    /// The step to show; `None` when finished (or there are no visible steps at all).
    pub fn current(&self) -> Option<StepView> {
        if self.done {
            return None;
        }
        let v = self.visits.last()?;
        Some(self.view(v, self.visits.len() - 1))
    }

    /// Accepts the selections of the current step (group id -> option ids; groups left out keep
    /// what is shown), validates them and moves to the next visible step or finishes.
    pub fn next(&mut self, selections: &HashMap<String, Vec<String>>, env: &dyn FomodEnv) -> Result<(), String> {
        if self.done {
            return Err("Установщик уже пройден — шагов больше нет".to_owned());
        }
        let cur = self.visits.last().ok_or_else(|| "У этого установщика нет шагов".to_owned())?;
        let s = cur.step;
        let step = &self.cfg.steps[s];
        for gid in selections.keys() {
            if !(0..step.groups.len()).any(|gi| group_id(s, gi) == *gid) {
                return Err(format!("Неизвестная группа «{gid}» на шаге «{}»", step.name));
            }
        }
        let mut chosen_all = Vec::with_capacity(step.groups.len());
        for (gi, g) in step.groups.iter().enumerate() {
            let chosen = match selections.get(&group_id(s, gi)) {
                None => cur.sel[gi].clone(),
                Some(ids) => {
                    let mut v = vec![false; g.plugins.len()];
                    for id in ids {
                        let pi = (0..g.plugins.len())
                            .find(|&pi| option_id(s, gi, pi) == *id)
                            .ok_or_else(|| format!("Неизвестный вариант «{id}» в группе «{}»", g.name))?;
                        v[pi] = true;
                    }
                    v
                }
            };
            chosen_all.push(validate(g, &cur.types[gi], chosen)?);
        }
        self.memory.insert(s, chosen_all.clone());
        if let Some(cur) = self.visits.last_mut() {
            cur.sel = chosen_all;
        }
        let next = self.next_visible(s + 1, env);
        if let Some(cur) = self.visits.last_mut() {
            cur.is_last = next.is_none();
        }
        match next {
            Some(n) => self.enter(n, env),
            None => self.done = true,
        }
        Ok(())
    }

    /// Returns to the previous step (or from the finished state to the last step). The
    /// selections submitted there are restored; steps after it forget their flags.
    pub fn back(&mut self) -> Result<(), String> {
        if self.done {
            if self.visits.is_empty() {
                return Err("У этого установщика нет шагов — назад некуда".to_owned());
            }
            self.done = false;
            return Ok(());
        }
        if self.visits.len() <= 1 {
            return Err("Это первый шаг — назад некуда".to_owned());
        }
        self.visits.pop();
        Ok(())
    }

    /// All steps answered.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Final file list (empty until [`is_done`](Self::is_done)).
    pub fn plan(&self, env: &dyn FomodEnv) -> InstallPlan {
        self.plan_report(env).plan
    }

    /// [`plan`](Self::plan) with warnings about missing sources (Russian).
    pub fn plan_report(&self, env: &dyn FomodEnv) -> PlanReport {
        let mut report = PlanReport::default();
        if !self.done {
            report.warnings.push("Установщик ещё не пройден до конца".to_owned());
            return report;
        }
        if env.game_version().is_none() && self.cfg.uses_game_version() {
            report.warnings.push(GAME_VERSION_UNKNOWN.to_owned());
        }
        let flags = self.flags_of(&self.visits);
        let ctx = Ctx { env, flags: &flags };
        let mut items: Vec<&FileItem> = self.cfg.required.iter().collect();
        for (cond, files) in &self.cfg.conditional {
            if cond.eval(&ctx).is_ok() {
                items.extend(files);
            }
        }
        for v in &self.visits {
            for (gi, g) in self.cfg.steps[v.step].groups.iter().enumerate() {
                for (pi, p) in g.plugins.iter().enumerate() {
                    let selected = v.sel[gi][pi];
                    let usable = v.types[gi][pi] != OptionType::NotUsable;
                    items.extend(
                        p.files.iter().filter(|f| selected || f.always_install || (f.install_if_usable && usable)),
                    );
                }
            }
        }
        items.sort_by_key(|f| (f.priority, f.seq));
        for item in items {
            self.expand(item, &mut report);
        }
        report
    }

    /// The plan with the choices made so far (the shown selection of the current step
    /// included), also before the last step: what the slots and same-mod hints judge.
    pub fn plan_so_far(&self, env: &dyn FomodEnv) -> PlanReport {
        let mut report = PlanReport::default();
        let flags = self.flags_of(&self.visits);
        let ctx = Ctx { env, flags: &flags };
        let mut items: Vec<&FileItem> = self.cfg.required.iter().collect();
        for (cond, files) in &self.cfg.conditional {
            if cond.eval(&ctx).is_ok() {
                items.extend(files);
            }
        }
        for v in &self.visits {
            for (gi, g) in self.cfg.steps[v.step].groups.iter().enumerate() {
                for (pi, p) in g.plugins.iter().enumerate() {
                    let selected = v.sel[gi][pi];
                    let usable = v.types[gi][pi] != OptionType::NotUsable;
                    items.extend(
                        p.files.iter().filter(|f| selected || f.always_install || (f.install_if_usable && usable)),
                    );
                }
            }
        }
        items.sort_by_key(|f| (f.priority, f.seq));
        for item in items {
            self.expand(item, &mut report);
        }
        report
    }

    /// Every option of every step (visible or not): (id, name).
    pub fn all_options(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (s, step) in self.cfg.steps.iter().enumerate() {
            for (gi, g) in step.groups.iter().enumerate() {
                for (pi, p) in g.plugins.iter().enumerate() {
                    out.push((option_id(s, gi, pi), p.name.clone()));
                }
            }
        }
        out
    }

    /// The options chosen on the visited steps (the shown selection of the current one): (id,
    /// name).
    pub fn chosen_options(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for v in &self.visits {
            for (gi, g) in self.cfg.steps[v.step].groups.iter().enumerate() {
                for (pi, p) in g.plugins.iter().enumerate() {
                    if v.sel[gi][pi] {
                        out.push((option_id(v.step, gi, pi), p.name.clone()));
                    }
                }
            }
        }
        out
    }

    /// The files an option installs when it is chosen (`s{step}g{group}o{option}`, any step),
    /// with archive sources: for per-option hints (its plugins' masters, its SKSE DLLs).
    /// `None` for an unknown id.
    pub fn option_files(&self, option_id: &str) -> Option<InstallPlan> {
        let (s, gi, pi) = parse_option_id(option_id)?;
        let p = self.cfg.steps.get(s)?.groups.get(gi)?.plugins.get(pi)?;
        let mut report = PlanReport::default();
        for item in &p.files {
            self.expand(item, &mut report);
        }
        Some(report.plan)
    }

    /// Recap of the choices on the visited steps.
    pub fn summary(&self) -> Summary {
        let mut choices = Vec::new();
        for v in &self.visits {
            let step = &self.cfg.steps[v.step];
            for (gi, g) in step.groups.iter().enumerate() {
                choices.push(Choice {
                    step: step.name.clone(),
                    group: g.name.clone(),
                    options: g
                        .plugins
                        .iter()
                        .enumerate()
                        .filter(|(pi, _)| v.sel[gi][*pi])
                        .map(|(_, p)| p.name.clone())
                        .collect(),
                });
            }
        }
        Summary { choices }
    }

    // ---- internals -------------------------------------------------------------------------

    /// Flags set by the selected options of `visits`; the latest step wins, and inside one step
    /// the first option in display order (MO2's `testCondition` order).
    fn flags_of(&self, visits: &[Visit]) -> HashMap<String, String> {
        let mut flags = HashMap::new();
        for v in visits.iter().rev() {
            for (gi, g) in self.cfg.steps[v.step].groups.iter().enumerate() {
                for (pi, p) in g.plugins.iter().enumerate() {
                    if v.sel[gi][pi] {
                        for (name, value) in &p.flags {
                            flags.entry(name.clone()).or_insert_with(|| value.clone());
                        }
                    }
                }
            }
        }
        flags
    }

    /// First visible step at or after `from`, with the flags of all current visits.
    fn next_visible(&self, from: usize, env: &dyn FomodEnv) -> Option<usize> {
        let flags = self.flags_of(&self.visits);
        let ctx = Ctx { env, flags: &flags };
        (from..self.cfg.steps.len()).find(|&i| self.cfg.steps[i].visible.as_ref().is_none_or(|c| c.eval(&ctx).is_ok()))
    }

    /// Shows step `s`: evaluates option types and restores (or computes) the selection.
    fn enter(&mut self, s: usize, env: &dyn FomodEnv) {
        let flags = self.flags_of(&self.visits);
        let ctx = Ctx { env, flags: &flags };
        let step = &self.cfg.steps[s];
        let types: Vec<Vec<OptionType>> =
            step.groups.iter().map(|g| g.plugins.iter().map(|p| p.ty.eval(&ctx)).collect()).collect();
        let remembered = self.memory.get(&s);
        let sel: Vec<Vec<bool>> = step
            .groups
            .iter()
            .zip(&types)
            .enumerate()
            .map(|(gi, (g, t))| match remembered.and_then(|m| m.get(gi)).filter(|m| m.len() == t.len()) {
                Some(m) => restore(g.kind, t, m),
                None => defaults(g.kind, t),
            })
            .collect();
        self.visits.push(Visit { step: s, types, sel, is_last: true });
        let is_last = self.next_visible(s + 1, env).is_none();
        if let Some(v) = self.visits.last_mut() {
            v.is_last = is_last;
        }
    }

    fn view(&self, v: &Visit, index: usize) -> StepView {
        let step = &self.cfg.steps[v.step];
        let groups = step
            .groups
            .iter()
            .enumerate()
            .map(|(gi, g)| {
                let types = &v.types[gi];
                let all_forced = g.kind == GroupType::SelectAll
                    || (g.kind.single() && types.contains(&OptionType::Required));
                GroupView {
                    id: group_id(v.step, gi),
                    name: g.name.clone(),
                    kind: g.kind,
                    options: g
                        .plugins
                        .iter()
                        .enumerate()
                        .map(|(pi, p)| OptionView {
                            id: option_id(v.step, gi, pi),
                            name: p.name.clone(),
                            description: p.description.clone(),
                            image: p.image.as_deref().and_then(|path| self.image_for(path)),
                            kind: types[pi],
                            selected: v.sel[gi][pi],
                            disabled: all_forced
                                || matches!(types[pi], OptionType::Required | OptionType::NotUsable),
                            hints: Vec::new(),
                            pick: None,
                        })
                        .collect(),
                }
            })
            .collect();
        StepView {
            module: self.module.clone(),
            index,
            name: step.name.clone(),
            groups,
            can_back: index > 0,
            is_last: v.is_last,
            recommended: Vec::new(),
        }
    }

    /// An image path from the XML -> index of the file (relative to the folder containing
    /// `fomod/`; also tried relative to `fomod/` itself, a common authoring slip).
    fn resolve_image(&self, path: &str) -> Option<usize> {
        let rel = clean_path(path);
        if rel.is_empty() {
            return None;
        }
        self.index
            .get(&key(&format!("{}{rel}", self.base)))
            .or_else(|| self.index.get(&key(&format!("{}/{rel}", self.fomod_dir))))
            .copied()
    }

    fn image_for(&self, path: &str) -> Option<String> {
        let i = self.resolve_image(path)?;
        self.images.get(&self.keys[i]).cloned()
    }

    fn module_image_key(&self) -> Option<String> {
        let i = match &self.cfg.module_image {
            ModuleImage::Hidden => None,
            ModuleImage::Path(p) => self.resolve_image(p),
            ModuleImage::Screenshot => ["png", "jpg", "jpeg", "gif", "bmp", "webp"]
                .iter()
                .find_map(|ext| self.index.get(&key(&format!("{}/screenshot.{ext}", self.fomod_dir))).copied()),
        }?;
        Some(self.keys[i].clone())
    }

    /// Reads every referenced image once and converts them in parallel.
    fn load_images(&mut self, src: &dyn ModSource) {
        let mut wanted: Vec<usize> = Vec::new();
        for step in &self.cfg.steps {
            for g in &step.groups {
                for p in &g.plugins {
                    if let Some(i) = p.image.as_deref().and_then(|path| self.resolve_image(path)) {
                        wanted.push(i);
                    }
                }
            }
        }
        if let Some(k) = self.module_image_key()
            && let Some(&i) = self.index.get(&k)
        {
            wanted.push(i);
        }
        wanted.sort_unstable();
        wanted.dedup();
        let mut blobs = Vec::new();
        for i in wanted {
            let entry = &self.files[i];
            if entry.size > images::MAX_FILE_BYTES {
                continue;
            }
            if let Ok(bytes) = src.read(&entry.path) {
                blobs.push((self.keys[i].clone(), bytes));
            }
        }
        self.images = images::convert_all(blobs);
    }

    /// One `<file>`/`<folder>` -> planned files (sources resolved case-insensitively).
    fn expand(&self, item: &FileItem, report: &mut PlanReport) {
        let src_rel = clean_path(&item.source);
        let prefix_key = key(&format!("{}{src_rel}", self.base));
        let file_hit = if src_rel.is_empty() { None } else { self.index.get(&prefix_key).copied() };
        let depth = if prefix_key.is_empty() { 0 } else { prefix_key.split('/').count() };
        let fomod_prefix = format!("{}/", key(&self.fomod_dir));
        let folder_files = || -> Vec<usize> {
            self.keys
                .iter()
                .enumerate()
                .filter(|(_, k)| {
                    let inside = depth == 0
                        || (k.starts_with(&prefix_key) && k.as_bytes().get(prefix_key.len()) == Some(&b'/'));
                    // A folder meaning "everything" (source ".") never copies the installer itself.
                    inside && !(src_rel.is_empty() && k.starts_with(&fomod_prefix))
                })
                .map(|(i, _)| i)
                .collect()
        };

        let as_folder = |dest_dir: String, report: &mut PlanReport| -> bool {
            let hits = folder_files();
            for &i in &hits {
                let f = &self.files[i];
                let rel: Vec<&str> = components(&f.path).skip(depth).collect();
                report.plan.files.push(PlannedFile {
                    source: f.path.clone(),
                    dest: join(&dest_dir, &sanitize(&rel.join("/"))),
                    priority: item.priority,
                });
            }
            !hits.is_empty()
        };

        if item.folder {
            let dest_dir = sanitize(&clean_path(item.destination.as_deref().unwrap_or(&item.source)));
            if as_folder(dest_dir.clone(), report) {
                return;
            }
            // <folder> naming a single file: install it into the destination folder.
            if let Some(i) = file_hit {
                let f = &self.files[i];
                report.plan.files.push(PlannedFile {
                    source: f.path.clone(),
                    dest: join(&dest_dir, &sanitize(file_name(&f.path))),
                    priority: item.priority,
                });
                return;
            }
            if !item.source.eq_ignore_ascii_case("no folder") {
                report.warnings.push(format!("Нет папки «{}» в архиве — её файлы не будут установлены", item.source));
            }
            return;
        }

        let dest_for = |name: &str| -> String {
            match item.destination.as_deref() {
                None => sanitize(&src_rel),
                Some(d) if d.is_empty() || d.ends_with('/') || d.ends_with('\\') => {
                    join(&sanitize(&clean_path(d)), &sanitize(name))
                }
                Some(d) => {
                    let d = sanitize(&clean_path(d));
                    if d.is_empty() { sanitize(name) } else { d }
                }
            }
        };
        if let Some(i) = file_hit {
            let f = &self.files[i];
            report.plan.files.push(PlannedFile {
                source: f.path.clone(),
                dest: dest_for(file_name(&f.path)),
                priority: item.priority,
            });
            return;
        }
        // <file> naming a folder: MO2 copies the whole folder (named like the destination).
        let folder_name = src_rel.rsplit('/').next().unwrap_or("").to_owned();
        if !src_rel.is_empty() && as_folder(dest_for(&folder_name), report) {
            return;
        }
        report.warnings.push(format!("Нет файла «{}» в архиве — он не будет установлен", item.source));
    }
}

/// `s{step}g{group}`, indices after sorting.
fn group_id(step: usize, group: usize) -> String {
    format!("s{step}g{group}")
}

/// `s{step}g{group}o{option}`, indices after sorting.
fn option_id(step: usize, group: usize, option: usize) -> String {
    format!("s{step}g{group}o{option}")
}

/// `s{step}g{group}o{option}` → indices.
fn parse_option_id(id: &str) -> Option<(usize, usize, usize)> {
    let rest = id.strip_prefix('s')?;
    let (s, rest) = rest.split_once('g')?;
    let (g, o) = rest.split_once('o')?;
    Some((s.parse().ok()?, g.parse().ok()?, o.parse().ok()?))
}

/// Default selection the first time a group is shown (MO2's `displayCurrentPage`).
fn defaults(kind: GroupType, types: &[OptionType]) -> Vec<bool> {
    let first = |t: OptionType| types.iter().position(|x| *x == t);
    let mut sel = vec![false; types.len()];
    match kind {
        GroupType::SelectAll => sel.fill(true),
        GroupType::SelectExactlyOne | GroupType::SelectAtMostOne => {
            let pick = first(OptionType::Required).or_else(|| first(OptionType::Recommended)).or_else(|| {
                if kind == GroupType::SelectExactlyOne {
                    first(OptionType::Optional).or_else(|| first(OptionType::CouldBeUsable))
                } else {
                    None
                }
            });
            if let Some(i) = pick {
                sel[i] = true;
            }
        }
        GroupType::SelectAtLeastOne | GroupType::SelectAny => {
            for (s, t) in sel.iter_mut().zip(types) {
                *s = matches!(t, OptionType::Required | OptionType::Recommended);
            }
            if kind == GroupType::SelectAtLeastOne
                && !sel.contains(&true)
                && let Some(i) = first(OptionType::Optional).or_else(|| first(OptionType::CouldBeUsable))
            {
                sel[i] = true;
            }
        }
    }
    sel
}

/// A remembered selection shown again: the user's choice, re-checked against the (possibly
/// changed) option types.
fn restore(kind: GroupType, types: &[OptionType], remembered: &[bool]) -> Vec<bool> {
    let n = types.len();
    match kind {
        GroupType::SelectAll => vec![true; n],
        GroupType::SelectExactlyOne | GroupType::SelectAtMostOne => {
            if types.contains(&OptionType::Required) {
                return defaults(kind, types);
            }
            let keep = (0..n).find(|&i| remembered[i] && types[i] != OptionType::NotUsable);
            match keep {
                Some(i) => (0..n).map(|j| j == i).collect(),
                None if kind == GroupType::SelectExactlyOne => defaults(kind, types),
                None => vec![false; n],
            }
        }
        GroupType::SelectAtLeastOne | GroupType::SelectAny => {
            let sel: Vec<bool> = (0..n)
                .map(|i| match types[i] {
                    OptionType::Required => true,
                    OptionType::NotUsable => false,
                    _ => remembered[i],
                })
                .collect();
            if kind == GroupType::SelectAtLeastOne && !sel.contains(&true) { defaults(kind, types) } else { sel }
        }
    }
}

/// Checks a submitted group selection against the group type and option types.
fn validate(g: &Group, types: &[OptionType], chosen: Vec<bool>) -> Result<Vec<bool>, String> {
    let n = chosen.len();
    let usable = types.iter().any(|t| *t != OptionType::NotUsable);
    let not_usable = |chosen: &[bool]| -> Result<(), String> {
        match (0..n).find(|&i| chosen[i] && types[i] == OptionType::NotUsable) {
            Some(i) => {
                Err(format!("Вариант «{}» в группе «{}» недоступен в этой сборке", g.plugins[i].name, g.name))
            }
            None => Ok(()),
        }
    };
    let count = chosen.iter().filter(|b| **b).count();
    match g.kind {
        GroupType::SelectAll => Ok(vec![true; n]),
        GroupType::SelectExactlyOne | GroupType::SelectAtMostOne => {
            if let Some(r) = types.iter().position(|t| *t == OptionType::Required) {
                return Ok((0..n).map(|i| i == r).collect());
            }
            not_usable(&chosen)?;
            if count > 1 || (count == 0 && g.kind == GroupType::SelectExactlyOne && usable) {
                return Err(if g.kind == GroupType::SelectExactlyOne {
                    format!("В группе «{}» нужно выбрать ровно один вариант", g.name)
                } else {
                    format!("В группе «{}» можно выбрать не больше одного варианта", g.name)
                });
            }
            Ok(chosen)
        }
        GroupType::SelectAtLeastOne | GroupType::SelectAny => {
            not_usable(&chosen)?;
            let sel: Vec<bool> = (0..n).map(|i| chosen[i] || types[i] == OptionType::Required).collect();
            if g.kind == GroupType::SelectAtLeastOne && usable && !sel.contains(&true) {
                return Err(format!("В группе «{}» нужно выбрать хотя бы один вариант", g.name));
            }
            Ok(sel)
        }
    }
}

/// MO2's `findFomodDirectory`: a `fomod` folder at this level, else descend while the level
/// holds exactly one entry and it is a folder. Returns the folder path in original case.
fn find_fomod_dir(files: &[SourceEntry]) -> Option<String> {
    let comps: Vec<Vec<&str>> = files.iter().map(|f| components(&f.path).collect()).collect();
    let mut prefix: Vec<&str> = Vec::new();
    for _ in 0..32 {
        let d = prefix.len();
        let mut children: Vec<(String, bool)> = Vec::new();
        for c in &comps {
            if c.len() <= d || !c[..d].iter().zip(&prefix).all(|(a, b)| a.to_lowercase() == b.to_lowercase()) {
                continue;
            }
            let is_dir = c.len() > d + 1;
            if is_dir && c[d].eq_ignore_ascii_case("fomod") {
                prefix.push(c[d]);
                return Some(prefix.join("/"));
            }
            let lower = c[d].to_lowercase();
            if !children.iter().any(|(n, dir)| *n == lower && *dir == is_dir) {
                children.push((lower, is_dir));
            }
        }
        if children.len() != 1 || !children[0].1 {
            return None;
        }
        let wrapper = comps
            .iter()
            .find(|c| c.len() > d + 1 && c[d].to_lowercase() == children[0].0)
            .map(|c| c[d])?;
        prefix.push(wrapper);
    }
    None
}

/// Path components, any slashes, no empty or `.` parts.
fn components(path: &str) -> impl Iterator<Item = &str> {
    path.split(['/', '\\']).filter(|c| !c.is_empty() && *c != ".")
}

/// Lookup key: lowercase components joined by `/`.
fn key(path: &str) -> String {
    components(path).map(str::to_lowercase).collect::<Vec<_>>().join("/")
}

/// `\` -> `/`, no empty / `.` parts, `..` resolved without ever leaving the root.
fn clean_path(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for c in components(path.trim()) {
        if c == ".." {
            out.pop();
        } else {
            out.push(c);
        }
    }
    out.join("/")
}

/// Destination safety: no characters Windows treats specially (`C:`, `|`...).
fn sanitize(path: &str) -> String {
    path.chars().map(|c| if matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect()
}

fn join(dir: &str, rel: &str) -> String {
    match (dir.is_empty(), rel.is_empty()) {
        (true, _) => rel.to_owned(),
        (false, true) => dir.to_owned(),
        (false, false) => format!("{dir}/{rel}"),
    }
}

fn file_name(path: &str) -> &str {
    components(path).last().unwrap_or(path)
}
