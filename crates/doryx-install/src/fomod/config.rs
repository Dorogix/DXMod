//! `ModuleConfig.xml` (FOMOD 5.0, also accepts the 3.0/4.0 subset) and `info.xml`: the model,
//! the tolerant reader and the condition evaluator.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde::Serialize;

use super::xml::Element;
use super::{FileState, FomodEnv};

/// How many options a group lets the user pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GroupType {
    SelectExactlyOne,
    SelectAtMostOne,
    SelectAtLeastOne,
    SelectAll,
    SelectAny,
}

impl GroupType {
    /// Radio-button groups (at most one option).
    pub(crate) fn single(self) -> bool {
        matches!(self, GroupType::SelectExactlyOne | GroupType::SelectAtMostOne)
    }
}

/// An option's type, already evaluated against the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OptionType {
    Required,
    Recommended,
    Optional,
    CouldBeUsable,
    NotUsable,
}

/// A condition (`fileDependency`, `flagDependency`, version checks, nested `dependencies`).
#[derive(Debug, Clone)]
pub(crate) enum Cond {
    File { file: String, state: Result<FileState, String> },
    Flag { flag: String, value: String },
    Game { version: String },
    ScriptExtender { version: String },
    Fomm,
    Composite(Composite),
}

/// `compositeDependency`: And (default) / Or over conditions. Empty means "always true".
#[derive(Debug, Clone, Default)]
pub(crate) struct Composite {
    pub or: bool,
    pub items: Vec<Cond>,
}

/// `<file>` or `<folder>`.
#[derive(Debug, Clone)]
pub(crate) struct FileItem {
    pub source: String,
    pub destination: Option<String>,
    pub folder: bool,
    pub priority: i32,
    pub always_install: bool,
    pub install_if_usable: bool,
    /// Document order of the element in ModuleConfig.xml (ties of equal priority, as NMM/MO2).
    pub seq: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct TypeDesc {
    pub default: OptionType,
    pub patterns: Vec<(Composite, OptionType)>,
}

#[derive(Debug, Clone)]
pub(crate) struct Plugin {
    pub name: String,
    pub description: String,
    pub image: Option<String>,
    pub flags: Vec<(String, String)>,
    pub files: Vec<FileItem>,
    pub ty: TypeDesc,
}

#[derive(Debug, Clone)]
pub(crate) struct Group {
    pub name: String,
    pub kind: GroupType,
    pub plugins: Vec<Plugin>,
}

#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub name: String,
    pub visible: Option<Composite>,
    pub groups: Vec<Group>,
}

/// `moduleImage`: hidden (`showImage="false"`), an explicit path, or the FOMOD screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModuleImage {
    Hidden,
    Path(String),
    Screenshot,
}

#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub module_name: String,
    pub module_image: ModuleImage,
    pub module_deps: Option<Composite>,
    pub required: Vec<FileItem>,
    pub steps: Vec<Step>,
    pub conditional: Vec<(Composite, Vec<FileItem>)>,
    /// Non-fatal problems found while reading (Russian).
    pub warnings: Vec<String>,
}

/// `fomod/info.xml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FomodInfo {
    pub name: Option<String>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub website: Option<String>,
    pub description: Option<String>,
    /// Nexus mod id when the author filled `<Id>`.
    pub id: Option<String>,
}

impl FomodInfo {
    pub(crate) fn from_element(root: &Element) -> FomodInfo {
        let mut info = FomodInfo::default();
        let mut stack = vec![root];
        while let Some(el) = stack.pop() {
            let slot = match el.name.to_ascii_lowercase().as_str() {
                "name" => Some(&mut info.name),
                "author" => Some(&mut info.author),
                "version" => Some(&mut info.version),
                "website" => Some(&mut info.website),
                "description" => Some(&mut info.description),
                "id" => Some(&mut info.id),
                _ => None,
            };
            if let Some(slot) = slot {
                let text = el.deep_text().trim().to_owned();
                if slot.is_none() && !text.is_empty() {
                    *slot = Some(text);
                }
            }
            stack.extend(el.children.iter().rev());
        }
        info
    }
}

struct Reader {
    seq: usize,
    warnings: Vec<String>,
}

impl Config {
    /// Reads the `<config>` root element.
    pub(crate) fn from_element(root: &Element) -> Result<Config, String> {
        if !root.is("config") {
            return Err(format!("корневой элемент <{}>, а ожидался <config>", root.name));
        }
        let mut r = Reader { seq: 0, warnings: Vec::new() };
        let mut cfg = Config {
            module_name: String::new(),
            module_image: ModuleImage::Screenshot,
            module_deps: None,
            required: Vec::new(),
            steps: Vec::new(),
            conditional: Vec::new(),
            warnings: Vec::new(),
        };
        for el in &root.children {
            match el.name.to_ascii_lowercase().as_str() {
                "modulename" => cfg.module_name = el.deep_text().trim().to_owned(),
                "moduleimage" => {
                    cfg.module_image = if el.attr("showImage").is_some_and(|v| !parse_bool(v)) {
                        ModuleImage::Hidden
                    } else {
                        match el.attr("path").map(str::trim).filter(|p| !p.is_empty()) {
                            Some(p) => ModuleImage::Path(p.to_owned()),
                            None => ModuleImage::Screenshot,
                        }
                    }
                }
                "moduledependencies" => cfg.module_deps = Some(r.composite(el)),
                "requiredinstallfiles" => {
                    let files = r.file_list(el);
                    cfg.required.extend(files);
                }
                "installsteps" => cfg.steps = r.steps(el),
                "conditionalfileinstalls" => {
                    for patterns in el.children_named("patterns") {
                        for p in patterns.children_named("pattern") {
                            let mut cond = Composite::default();
                            let mut files = Vec::new();
                            for c in &p.children {
                                if c.is("dependencies") {
                                    cond = r.composite(c);
                                } else if c.is("files") {
                                    files.extend(r.file_list(c));
                                }
                            }
                            cfg.conditional.push((cond, files));
                        }
                    }
                }
                _ => r.warnings.push(format!("пропущен неизвестный элемент <{}>", el.name)),
            }
        }
        cfg.warnings = r.warnings;
        Ok(cfg)
    }
}

impl Reader {
    fn steps(&mut self, el: &Element) -> Vec<Step> {
        let order = self.order(el);
        let mut steps = Vec::new();
        for s in el.children_named("installStep") {
            let mut step = Step { name: attr_or_empty(s, "name"), visible: None, groups: Vec::new() };
            for c in &s.children {
                if c.is("visible") {
                    let comp = self.composite(c);
                    if !comp.items.is_empty() {
                        step.visible = Some(comp);
                    }
                } else if c.is("optionalFileGroups") {
                    let gorder = self.order(c);
                    let mut groups: Vec<Group> = c.children_named("group").map(|g| self.group(g)).collect();
                    sort_by_name(&mut groups, gorder, |g| &g.name);
                    step.groups.extend(groups);
                }
            }
            steps.push(step);
        }
        sort_by_name(&mut steps, order, |s| &s.name);
        steps
    }

    fn group(&mut self, g: &Element) -> Group {
        let name = attr_or_empty(g, "name");
        let type_attr = g.attr("type").unwrap_or("").trim();
        let mut kind = match type_attr.to_ascii_lowercase().as_str() {
            "selectexactlyone" => GroupType::SelectExactlyOne,
            "selectatmostone" => GroupType::SelectAtMostOne,
            "selectatleastone" => GroupType::SelectAtLeastOne,
            "selectall" => GroupType::SelectAll,
            "selectany" => GroupType::SelectAny,
            _ => {
                self.warnings.push(format!(
                    "группа «{name}»: неизвестный тип «{type_attr}», считаю «любое количество»"
                ));
                GroupType::SelectAny
            }
        };
        let mut plugins = Vec::new();
        for list in g.children_named("plugins") {
            let order = self.order(list);
            let mut part: Vec<Plugin> = list.children_named("plugin").map(|p| self.plugin(p)).collect();
            sort_by_name(&mut part, order, |p| &p.name);
            plugins.extend(part);
        }
        // MO2: a single option in a "pick one / at least one" group is simply always on, and a
        // single option in a "pick at most one" group is a plain checkbox.
        if plugins.len() == 1 {
            kind = match kind {
                GroupType::SelectExactlyOne | GroupType::SelectAtLeastOne => GroupType::SelectAll,
                GroupType::SelectAtMostOne => GroupType::SelectAny,
                k => k,
            };
        }
        Group { name, kind, plugins }
    }

    fn plugin(&mut self, p: &Element) -> Plugin {
        let mut plugin = Plugin {
            name: attr_or_empty(p, "name"),
            description: String::new(),
            image: None,
            flags: Vec::new(),
            files: Vec::new(),
            ty: TypeDesc { default: OptionType::Optional, patterns: Vec::new() },
        };
        for c in &p.children {
            match c.name.to_ascii_lowercase().as_str() {
                "description" => plugin.description = c.text.trim().to_owned(),
                "image" => {
                    plugin.image = c.attr("path").map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
                }
                "files" => {
                    let files = self.file_list(c);
                    plugin.files.extend(files);
                }
                "conditionflags" => {
                    for f in c.children_named("flag") {
                        let name = f.attr("name").unwrap_or("").to_owned();
                        if !name.is_empty() {
                            plugin.flags.push((name, f.deep_text().trim().to_owned()));
                        }
                    }
                }
                "typedescriptor" => plugin.ty = self.type_desc(c),
                _ => {}
            }
        }
        plugin.files.sort_by_key(|f| (f.priority, f.seq));
        plugin
    }

    fn type_desc(&mut self, td: &Element) -> TypeDesc {
        let mut out = TypeDesc { default: OptionType::Optional, patterns: Vec::new() };
        for c in &td.children {
            if c.is("type") {
                out.default = self.plugin_type(c);
            } else if c.is("dependencyType") {
                for d in &c.children {
                    if d.is("defaultType") {
                        out.default = self.plugin_type(d);
                    } else if d.is("patterns") {
                        for p in d.children_named("pattern") {
                            let mut cond = Composite::default();
                            let mut ty = OptionType::Optional;
                            for x in &p.children {
                                if x.is("dependencies") {
                                    cond = self.composite(x);
                                } else if x.is("type") {
                                    ty = self.plugin_type(x);
                                }
                            }
                            out.patterns.push((cond, ty));
                        }
                    }
                }
            }
        }
        out
    }

    fn plugin_type(&mut self, el: &Element) -> OptionType {
        let name = el.attr("name").unwrap_or("").trim();
        match name.to_ascii_lowercase().as_str() {
            "required" => OptionType::Required,
            "recommended" => OptionType::Recommended,
            "optional" => OptionType::Optional,
            "couldbeusable" => OptionType::CouldBeUsable,
            "notusable" => OptionType::NotUsable,
            _ => {
                self.warnings.push(format!("неизвестный тип варианта «{name}», считаю «необязательный»"));
                OptionType::Optional
            }
        }
    }

    fn file_list(&mut self, el: &Element) -> Vec<FileItem> {
        let mut out = Vec::new();
        for c in &el.children {
            let folder = c.is("folder");
            if !folder && !c.is("file") {
                continue;
            }
            self.seq += 1;
            let source = c.attr("source").unwrap_or("").trim().to_owned();
            // MO2/NMM: an empty source is the "option that installs nothing" idiom.
            if source.is_empty() {
                continue;
            }
            out.push(FileItem {
                source,
                destination: c.attr("destination").map(|d| d.trim().to_owned()),
                folder,
                priority: c.attr("priority").map(parse_int).unwrap_or(0),
                always_install: c.attr("alwaysInstall").is_some_and(parse_bool),
                install_if_usable: c.attr("installIfUsable").is_some_and(parse_bool),
                seq: self.seq,
            });
        }
        out
    }

    fn composite(&mut self, el: &Element) -> Composite {
        let op = el.attr("operator").unwrap_or("And").trim();
        let or = op.eq_ignore_ascii_case("or");
        if !or && !op.eq_ignore_ascii_case("and") {
            self.warnings.push(format!("неизвестный оператор условий «{op}», считаю «И»"));
        }
        let mut items = Vec::new();
        for c in &el.children {
            let cond = match c.name.to_ascii_lowercase().as_str() {
                "filedependency" => {
                    let file = c.attr("file").unwrap_or("").trim().to_owned();
                    let state_attr = c.attr("state").unwrap_or("").trim();
                    let state = match state_attr.to_ascii_lowercase().as_str() {
                        "active" => Ok(FileState::Active),
                        "inactive" => Ok(FileState::Inactive),
                        "missing" => Ok(FileState::Missing),
                        _ => Err(state_attr.to_owned()),
                    };
                    Cond::File { file, state }
                }
                "flagdependency" => Cond::Flag {
                    flag: c.attr("flag").unwrap_or("").to_owned(),
                    value: c.attr("value").unwrap_or("").to_owned(),
                },
                "gamedependency" => Cond::Game { version: c.attr("version").unwrap_or("").trim().to_owned() },
                "fommdependency" => Cond::Fomm,
                "fosedependency" | "scriptextenderdependency" | "skse64dependency" | "sksedependency" => {
                    Cond::ScriptExtender { version: c.attr("version").unwrap_or("").trim().to_owned() }
                }
                "dependencies" => Cond::Composite(self.composite(c)),
                _ => {
                    self.warnings.push(format!("пропущено неизвестное условие <{}>", c.name));
                    continue;
                }
            };
            items.push(cond);
        }
        Composite { or, items }
    }

    fn order(&mut self, el: &Element) -> Order {
        match el.attr("order").map(str::trim) {
            None => Order::Ascending,
            Some(o) if o.eq_ignore_ascii_case("ascending") => Order::Ascending,
            Some(o) if o.eq_ignore_ascii_case("descending") => Order::Descending,
            Some(o) if o.eq_ignore_ascii_case("explicit") => Order::Explicit,
            Some(o) => {
                self.warnings.push(format!("неизвестный порядок «{o}», считаю «по алфавиту»"));
                Order::Ascending
            }
        }
    }
}

/// `order` attribute of steps, groups and plugins (XSD default: Ascending).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    Ascending,
    Descending,
    Explicit,
}

fn sort_by_name<T>(items: &mut [T], order: Order, name: impl Fn(&T) -> &str) {
    let cmp = |a: &T, b: &T| compare_names(name(a), name(b));
    match order {
        Order::Ascending => items.sort_by(cmp),
        Order::Descending => items.sort_by(|a, b| cmp(b, a)),
        Order::Explicit => {}
    }
}

/// Alphabetical, case-insensitive first (as NMM/Vortex show it), then by case.
fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

fn attr_or_empty(el: &Element, name: &str) -> String {
    el.attr(name).unwrap_or("").trim().to_owned()
}

fn parse_bool(v: &str) -> bool {
    let v = v.trim();
    v.eq_ignore_ascii_case("true") || v == "1"
}

fn parse_int(v: &str) -> i32 {
    let v = v.trim();
    v.parse::<i32>().unwrap_or_else(|_| {
        // "+5", "5.0", "  7abc": take the leading integer like MO2's QString::toInt fallback (0).
        let sign = if v.starts_with('-') { -1 } else { 1 };
        let digits: String = v.trim_start_matches(['+', '-']).chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<i32>().map(|n| n * sign).unwrap_or(0)
    })
}

/// Everything a condition can look at: the build (through [`FomodEnv`]) and the current flags.
pub(crate) struct Ctx<'a> {
    pub env: &'a dyn FomodEnv,
    pub flags: &'a HashMap<String, String>,
}

/// Session warning when a `gameDependency` was skipped because the game version is unknown.
pub const GAME_VERSION_UNKNOWN: &str = "Версия игры неизвестна — условие по версии пропущено";

impl Cond {
    /// The condition (or one nested in it) checks the game version.
    fn uses_game_version(&self) -> bool {
        match self {
            Cond::Game { .. } => true,
            Cond::Composite(c) => c.uses_game_version(),
            _ => false,
        }
    }
}

impl Config {
    /// Some condition of the installer (module dependencies, visible steps, option types,
    /// conditional installs) checks the game version.
    pub(crate) fn uses_game_version(&self) -> bool {
        let deps = self.module_deps.iter();
        let visible = self.steps.iter().filter_map(|s| s.visible.as_ref());
        let types = self
            .steps
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.plugins)
            .flat_map(|p| p.ty.patterns.iter().map(|(c, _)| c));
        let conditional = self.conditional.iter().map(|(c, _)| c);
        deps.chain(visible).chain(types).chain(conditional).any(Composite::uses_game_version)
    }
}

impl Composite {
    fn uses_game_version(&self) -> bool {
        self.items.iter().any(Cond::uses_game_version)
    }

    /// `Ok` when satisfied, otherwise the reason in Russian.
    pub(crate) fn eval(&self, ctx: &Ctx<'_>) -> Result<(), String> {
        if self.items.is_empty() {
            return Ok(());
        }
        if self.or {
            let mut reasons = Vec::new();
            for c in &self.items {
                match c.eval(ctx) {
                    Ok(()) => return Ok(()),
                    Err(e) => reasons.push(e),
                }
            }
            Err(format!("не выполнено ни одно из условий: {}", reasons.join("; или ")))
        } else {
            self.items.iter().try_for_each(|c| c.eval(ctx))
        }
    }
}

impl TypeDesc {
    pub(crate) fn eval(&self, ctx: &Ctx<'_>) -> OptionType {
        self.patterns.iter().find(|(c, _)| c.eval(ctx).is_ok()).map_or(self.default, |(_, t)| *t)
    }
}

impl Cond {
    fn eval(&self, ctx: &Ctx<'_>) -> Result<(), String> {
        match self {
            Cond::Composite(c) => c.eval(ctx),
            Cond::Fomm => Ok(()),
            Cond::Flag { flag, value } => {
                let have = ctx.flags.get(flag).map(String::as_str);
                let ok = match have {
                    Some(v) => v == value,
                    None => value.is_empty(),
                };
                if ok {
                    return Ok(());
                }
                Err(match (have, value.is_empty()) {
                    (Some(v), true) => format!("флаг «{flag}» не должен быть задан, а он «{v}»"),
                    (Some(v), false) => format!("флаг «{flag}» должен быть «{value}», а он «{v}»"),
                    (None, _) => format!("флаг «{flag}» должен быть «{value}», а он не задан"),
                })
            }
            Cond::File { file, state } => {
                let want = match state {
                    Ok(s) => *s,
                    Err(bad) => return Err(format!("неизвестное состояние «{bad}» для файла «{file}»")),
                };
                let have = ctx.env.file_state(file);
                if have == want {
                    return Ok(());
                }
                let have_ru = state_ru(have);
                Err(match want {
                    FileState::Active => format!("нужен включённый «{file}», а он {have_ru}"),
                    FileState::Inactive => format!("«{file}» должен быть установлен и выключен, а он {have_ru}"),
                    FileState::Missing => format!("«{file}» должен отсутствовать, а он {have_ru}"),
                })
            }
            // An unknown game version does not block anything (as tolerant installers do): the
            // wizard warns once instead ([`GAME_VERSION_UNKNOWN`]).
            Cond::Game { version } => match ctx.env.game_version() {
                Some(have) if version_le(version, &have) => Ok(()),
                Some(have) => Err(format!("нужна игра версии {version} или новее, а установлена {have}")),
                None => Ok(()),
            },
            Cond::ScriptExtender { version } => match ctx.env.script_extender_version() {
                Some(have) if version_le(version, &have) => Ok(()),
                Some(have) => Err(format!("нужен SKSE версии {version} или новее, а установлен {have}")),
                None => Err(format!("нужен SKSE версии {version} или новее, а SKSE не найден")),
            },
        }
    }
}

fn state_ru(s: FileState) -> &'static str {
    match s {
        FileState::Active => "включён",
        FileState::Inactive => "выключен",
        FileState::Missing => "отсутствует",
    }
}

/// `required <= have`, comparing up to four numeric parts like MO2's `FOMOD::Version`.
pub(crate) fn version_le(required: &str, have: &str) -> bool {
    version_parts(required) <= version_parts(have)
}

fn version_parts(v: &str) -> [u64; 4] {
    let mut out = [0u64; 4];
    for (slot, part) in out.iter_mut().zip(v.trim().split(['.', ',', '-', ' '])) {
        let digits: String = part.trim().chars().take_while(char::is_ascii_digit).collect();
        *slot = digits.parse().unwrap_or(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_like_mo2() {
        assert!(version_le("1.6.1170", "1.6.1170.0"));
        assert!(version_le("1.5.97.0", "1.6.640.0"));
        assert!(!version_le("1.6.1170.0", "1.6.640.0"));
        assert!(!version_le("1.6", "1.5.97.0"));
        assert!(version_le("", "1.0"));
    }

    #[test]
    fn ints_are_lenient() {
        assert_eq!(parse_int(" 5 "), 5);
        assert_eq!(parse_int("-3"), -3);
        assert_eq!(parse_int("7abc"), 7);
        assert_eq!(parse_int("x"), 0);
    }
}
