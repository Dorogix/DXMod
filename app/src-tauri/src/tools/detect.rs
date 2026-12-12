//! Finding the tools of a build (read only): the exe the user picked, the copy DXMod installed,
//! MO2 executables, `<instance>\tools\**`, then the mods (enabled first). For the exe found:
//! its version, the effective arguments, the output mod, the requirements and the settings of
//! the tool itself that decide which game it sees (BodySlide `Config.xml`, Pandora
//! `Settings.json`, Synthesis `PipelineSettings.json`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use doryx_core::Executable as CoreExecutable;
use doryx_core::text::{eq_fold, fold_case};
use rayon::prelude::*;
use serde_json::Value;

use super::args::{self, ArgPaths, BuiltArgs, same_path};
use super::registry::{Registry, Require, ToolSpec};
use super::store::{LastRun, ToolState, ToolsFile};

/// Depth of the `<instance>\tools` search (`tools\X\Y\tool.exe` = 3).
const TOOLS_DEPTH: usize = 3;
/// Entries looked at in `<instance>\tools` at most.
const TOOLS_BUDGET: usize = 40_000;
/// Folders never searched below `<instance>\tools` (big data folders of tools).
const SKIP_DIRS: [&str; 8] = [
    "data", "logs", "cache", "edit scripts", ".git", "node_modules", "backup", "temp",
];
/// Folder of DXMod's portable .NET SDK inside `<instance>\tools`.
pub const DOTNET_DIR: &str = "dotnet";

/// One mod of the profile, as detection needs it.
#[derive(Debug, Clone)]
pub struct ModSnap {
    pub name: String,
    pub path: PathBuf,
    pub enabled: bool,
    /// The mod's Nexus page (`crate::nexus::meta_page_id`).
    pub nexus_id: Option<i64>,
    pub version: Option<String>,
}

/// .NET and Visual C++ on this PC.
#[derive(Debug, Clone, Default)]
pub struct ProgramsEnv {
    /// Folders with a `dotnet.exe` (system install, `DOTNET_ROOT`, DXMod's portable copy).
    pub dotnet_roots: Vec<PathBuf>,
    /// `vcruntime140.dll` and `msvcp140.dll` in System32.
    pub vcredist: bool,
}

impl ProgramsEnv {
    /// The real machine: `%ProgramFiles%\dotnet`, `DOTNET_ROOT`, `<instance>\tools\dotnet`.
    pub fn detect(instance_tools: &Path) -> ProgramsEnv {
        let mut roots = Vec::new();
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            roots.push(PathBuf::from(pf).join("dotnet"));
        }
        if let Some(r) = std::env::var_os("DOTNET_ROOT") {
            roots.push(PathBuf::from(r));
        }
        roots.push(instance_tools.join(DOTNET_DIR));
        roots.retain(|r| r.join("dotnet.exe").is_file());
        let sys = std::env::var_os("WINDIR")
            .map(|w| PathBuf::from(w).join("System32"))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32"));
        ProgramsEnv {
            dotnet_roots: roots,
            vcredist: sys.join("vcruntime140.dll").is_file() && sys.join("msvcp140.dll").is_file(),
        }
    }

    /// Majors of the SDKs (`<root>\sdk\<version>`), highest first.
    pub fn sdk_majors(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .dotnet_roots
            .iter()
            .flat_map(|r| version_dirs(&r.join("sdk")))
            .collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v.dedup();
        v
    }

    /// Whether a runtime `framework` (`Microsoft.WindowsDesktop.App`) of `major` is installed.
    pub fn has_runtime(&self, framework: &str, major: u32) -> bool {
        self.dotnet_roots
            .iter()
            .any(|r| version_dirs(&r.join("shared").join(framework)).contains(&major))
    }

    /// Majors of `Microsoft.NETCore.App`.
    pub fn runtime_majors(&self, framework: &str) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .dotnet_roots
            .iter()
            .flat_map(|r| version_dirs(&r.join("shared").join(framework)))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Majors of the `N.x.y` folders in `dir`.
fn version_dirs(dir: &Path) -> Vec<u32> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.split('.').next()?.parse::<u32>().ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Everything detection reads, taken from the session (or built by a test).
#[derive(Debug, Clone)]
pub struct DetectInput {
    pub instance_dir: PathBuf,
    pub mods_dir: PathBuf,
    pub game_dir: PathBuf,
    pub data_dir: PathBuf,
    /// The instance's overwrite (a `realOutput` tool without an output mod writes into it).
    pub overwrite_dir: PathBuf,
    pub executables: Vec<CoreExecutable>,
    /// Profile mods (no separators, backups or foreign entries).
    pub mods: Vec<ModSnap>,
    /// `[custom_overwrites]` of the profile: (executable title, mod).
    pub custom_overwrites: Vec<(String, String)>,
    pub store: ToolsFile,
    pub programs: ProgramsEnv,
}

impl DetectInput {
    pub fn tools_dir(&self) -> PathBuf {
        self.instance_dir.join("tools")
    }

    /// `<instance>\dxmod\tool-output\<id>`: where `folder` tools write.
    pub fn output_dir(&self, id: &str) -> PathBuf {
        self.instance_dir.join("dxmod").join("tool-output").join(id)
    }

    fn find_mod(&self, name: &str) -> Option<&ModSnap> {
        self.mods.iter().find(|m| eq_fold(&m.name, name))
    }

    /// The mod a real folder is (or is inside of).
    fn mod_of(&self, path: &Path) -> Option<&ModSnap> {
        self.mods.iter().find(|m| {
            let p = fold_case(&path.to_string_lossy()).into_owned();
            let base = fold_case(&m.path.to_string_lossy()).trim_end_matches('\\').to_string();
            p == base || p.starts_with(&format!("{base}\\"))
        })
    }
}

/// Where an exe was found (`ToolInfo.source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Mo2,
    Tools,
    Mod,
    Dxmod,
    User,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Mo2 => "mo2",
            Source::Tools => "tools",
            Source::Mod => "mod",
            Source::Dxmod => "dxmod",
            Source::User => "user",
        }
    }
}

/// A detected tool: what `listTools` shows and `runTool` starts.
#[derive(Debug, Clone)]
pub struct Detected {
    pub id: String,
    pub exe: Option<PathBuf>,
    pub source: Option<Source>,
    /// The MO2 executable of this tool (even when its binary is gone).
    pub mo2_title: Option<String>,
    /// Title used for the launch and the `custom_overwrites` key.
    pub title: String,
    pub working_dir: Option<PathBuf>,
    pub steam_app_id: Option<String>,
    pub version: Option<String>,
    pub args: BuiltArgs,
    /// Effective output mod (`None` = overwrite).
    pub output_mod: Option<String>,
    /// The output mod comes from the tool's own settings (BodySlide / Pandora).
    pub output_from_tool: bool,
    pub suggested_output: Option<String>,
    /// `folder` tools: where the tool writes before DXMod copies it into the output mod.
    pub output_dir: Option<PathBuf>,
    pub problems: Vec<String>,
    pub requires: Vec<String>,
    pub last_run: Option<LastRun>,
    /// Synthesis: its patchers must be built outside the VFS first (`ToolInfo.needsPrepare`).
    pub needs_prepare: bool,
}

fn file_name_lower(p: &Path) -> String {
    p.file_name()
        .map(|f| fold_case(&f.to_string_lossy()).into_owned())
        .unwrap_or_default()
}

fn is_exe_of(spec: &ToolSpec, p: &Path) -> bool {
    let name = file_name_lower(p);
    spec.exe.iter().any(|e| fold_case(e) == name)
}

/// Whether an MO2 executable is this tool.
fn mo2_matches(reg: &Registry, spec: &ToolSpec, e: &CoreExecutable) -> bool {
    let has_any = |list: &[String]| list.iter().any(|a| args::has_flag(&e.arguments, a));
    if is_exe_of(spec, &e.binary) {
        return !has_any(&spec.not_args);
    }
    match &spec.fallback {
        Some(f) => {
            reg.get(&f.tool).is_some_and(|t| is_exe_of(t, &e.binary)) && has_any(&spec.with_args)
        }
        None => false,
    }
}

/// Exe files of `spec` below `<instance>\tools` (bounded walk), shallowest first.
fn find_in_tools(tools: &Path, spec: &ToolSpec) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = 0usize;
    let mut level = vec![tools.to_path_buf()];
    for depth in 1..=TOOLS_DEPTH {
        let mut next = Vec::new();
        for dir in &level {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            let mut entries: Vec<_> = rd.flatten().collect();
            entries.sort_by_key(|e| fold_case(&e.file_name().to_string_lossy()).into_owned());
            for e in entries {
                seen += 1;
                if seen > TOOLS_BUDGET {
                    return found;
                }
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    let n = fold_case(&e.file_name().to_string_lossy()).into_owned();
                    if depth < TOOLS_DEPTH && !SKIP_DIRS.contains(&n.as_str()) && n != DOTNET_DIR {
                        next.push(p);
                    }
                } else if ft.is_file() && is_exe_of(spec, &p) {
                    found.push(p);
                }
            }
        }
        level = next;
    }
    // Preferred exe names first (SSEEdit64.exe before SSEEdit.exe in one folder).
    let rank = |p: &PathBuf| {
        let n = file_name_lower(p);
        spec.exe.iter().position(|e| fold_case(e) == n).unwrap_or(usize::MAX)
    };
    found.sort_by_key(|p| (p.components().count(), rank(p)));
    found
}

/// The exe of `spec` in a folder DXMod just unpacked (the folder itself or up to two levels
/// below it, or a `modSubdirs` folder), preferred names first.
pub fn find_exe_below(dir: &Path, spec: &ToolSpec) -> Option<PathBuf> {
    let direct = std::iter::once(dir.to_path_buf()).chain(spec.mod_subdirs.iter().map(|s| dir.join(s)));
    for d in direct {
        if let Some(p) = spec.exe.iter().map(|e| d.join(e)).find(|p| p.is_file()) {
            return Some(p);
        }
    }
    find_in_tools(dir, spec).into_iter().next()
}

/// Exe files of every tool in every mod folder (root and `modSubdirs`), read in parallel.
/// Returns (tool id, mod name, exe).
pub fn find_in_mods(reg: &Registry, mods: &[ModSnap]) -> Vec<(String, String, PathBuf)> {
    let subdirs: HashSet<String> = reg
        .tools
        .iter()
        .flat_map(|t| t.mod_subdirs.iter().map(|s| s.to_string()))
        .collect();
    mods.par_iter()
        .flat_map_iter(|m| {
            let mut out = Vec::new();
            let mut dirs = vec![m.path.clone()];
            dirs.extend(subdirs.iter().map(|s| m.path.join(s)));
            for d in dirs {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) {
                        continue;
                    }
                    for t in &reg.tools {
                        if is_exe_of(t, &p) {
                            out.push((t.id.clone(), m.name.clone(), p.clone()));
                        }
                    }
                }
            }
            out
        })
        .collect()
}

/// A version in a folder name (`SSEEdit 4.1.5f`, `Pandora Behaviour Engine v4.4.0-beta`).
pub fn version_in_name(name: &str) -> Option<String> {
    let b: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < b.len() {
        let starts = b[i].is_ascii_digit()
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric() || b[i - 1] == 'v' || b[i - 1] == 'V');
        if !starts {
            i += 1;
            continue;
        }
        let mut j = i;
        let mut dots = 0;
        while j < b.len() && (b[j].is_ascii_digit() || (b[j] == '.' && j + 1 < b.len() && b[j + 1].is_ascii_digit())) {
            if b[j] == '.' {
                dots += 1;
            }
            j += 1;
        }
        if dots == 0 {
            i = j;
            continue;
        }
        // One letter (4.1.5f), then a pre-release tag (-beta, -beta.2).
        if j < b.len() && b[j].is_ascii_lowercase() && (j + 1 == b.len() || !b[j + 1].is_ascii_alphanumeric()) {
            j += 1;
        }
        if j + 1 < b.len() && b[j] == '-' && b[j + 1].is_ascii_alphabetic() {
            let mut k = j + 1;
            while k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == '.') {
                k += 1;
            }
            j = k;
        }
        return Some(b[i..j].iter().collect::<String>().trim_end_matches('.').to_string());
    }
    None
}

/// The numbers of a version (`4.1.5.0` → `[4, 1, 5]` without trailing zeros past three).
fn numbers(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit())
        .take_while(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// `4.4.0-beta+Branch…` → `4.4.0-beta`; `4.1.5.0` → `4.1.5`; `0.36.6.0` → `0.36.6`.
pub fn clean_pe_version(v: &str) -> Option<String> {
    let v = v.split('+').next()?.trim().trim_start_matches(['v', 'V']);
    if !v.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let v = v.replace(", ", ".").replace(',', ".");
    let mut parts: Vec<&str> = v.split('.').collect();
    while parts.len() > 3 && parts.last() == Some(&"0") {
        parts.pop();
    }
    Some(parts.join("."))
}

/// The version of `exe` by the sources of `spec`.
pub fn read_version(spec: &ToolSpec, exe: &Path, in_mod: Option<&ModSnap>) -> Option<String> {
    let (product, file) = crate::runtime::version_strings(exe);
    let pe = product
        .as_deref()
        .and_then(clean_pe_version)
        .or_else(|| file.as_deref().and_then(clean_pe_version))
        .or_else(|| crate::runtime::file_version(exe).as_deref().and_then(clean_pe_version));
    let agrees = |v: &str| match pe.as_deref() {
        Some(p) => {
            let (a, b) = (numbers(v), numbers(p));
            let n = a.len().min(b.len()).min(3);
            n >= 2 && a[..n] == b[..n]
        }
        None => true,
    };
    for src in &spec.version {
        let v = match src.as_str() {
            "pe" => pe.clone(),
            "folder" => {
                let dir = exe.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned());
                let names = [dir, in_mod.map(|m| m.name.clone())];
                names
                    .into_iter()
                    .flatten()
                    .filter_map(|n| version_in_name(&n))
                    .find(|v| agrees(v))
            }
            "meta" => in_mod
                .and_then(|m| m.version.clone())
                .filter(|v| !v.trim().is_empty() && !doryx_nexus::text::is_date_version(v)),
            "log" => spec.log_files.iter().find_map(|f| {
                let p = exe.parent()?.join(f);
                let head = read_head(&p, 512)?;
                let first = head.lines().next()?.to_string();
                let v = first.split_whitespace().nth(1)?.to_string();
                (v.starts_with(|c: char| c.is_ascii_digit()) && agrees(&v)).then_some(v)
            }),
            _ => None,
        };
        if v.is_some() {
            return v;
        }
    }
    None
}

fn read_head(p: &Path, max: usize) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let mut buf = vec![0u8; max];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    let buf = buf.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&buf).to_vec();
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Inner text of the first `<tag>` of an XML document (unescaped `&amp;` etc.).
pub fn xml_tag(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{tag}>"))? + start;
    Some(
        text[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
            .trim()
            .to_string(),
    )
}

/// The tool's own settings file DXMod reads or edits.
pub fn config_file(spec: &ToolSpec, exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    match spec.config.as_deref()? {
        "bodyslide" => Some(dir.join("Config.xml")),
        "pandora" => Some(dir.join("Settings.json")),
        "synthesis" => Some(dir.join("PipelineSettings.json")),
        _ => None,
    }
}

/// What a tool's own settings say: (Data folder, output folder, Synthesis profiles without a
/// Data override, Synthesis `DotNetPathOverride`).
#[derive(Debug, Clone, Default)]
pub struct ToolConfig {
    pub data: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub synthesis_unset: usize,
    pub dotnet_override: Option<PathBuf>,
    /// Exists but cannot be read.
    pub unreadable: bool,
}

pub fn read_config(spec: &ToolSpec, exe: &Path) -> Option<ToolConfig> {
    let path = config_file(spec, exe)?;
    let data = std::fs::read(&path).ok()?;
    let text = String::from_utf8_lossy(data.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&data)).into_owned();
    let some_path = |s: Option<String>| s.filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    let mut cfg = ToolConfig::default();
    match spec.config.as_deref() {
        Some("bodyslide") => {
            cfg.data = some_path(xml_tag(&text, "GameDataPath"));
            cfg.output = some_path(xml_tag(&text, "OutputDataPath"));
        }
        Some("pandora") => match serde_json::from_str::<Value>(&text) {
            Ok(v) => {
                let g = &v["games"]["SkyrimSE"];
                cfg.data = some_path(g["gameDataPath"].as_str().map(str::to_string));
                cfg.output = some_path(g["outputPath"].as_str().map(str::to_string));
            }
            Err(_) => cfg.unreadable = true,
        },
        Some("synthesis") => match serde_json::from_str::<Value>(&text) {
            Ok(v) => {
                cfg.dotnet_override = some_path(v["DotNetPathOverride"].as_str().map(str::to_string));
                for p in v["Profiles"].as_array().into_iter().flatten() {
                    if p["TargetRelease"].as_str().is_some_and(|r| r.eq_ignore_ascii_case("SkyrimSE")) {
                        match p["DataPathOverride"].as_str().filter(|s| !s.trim().is_empty()) {
                            Some(d) => cfg.data = cfg.data.take().or_else(|| Some(PathBuf::from(d))),
                            None => cfg.synthesis_unset += 1,
                        }
                    }
                }
            }
            Err(_) => cfg.unreadable = true,
        },
        _ => return None,
    }
    Some(cfg)
}

/// Frameworks a framework-dependent .NET exe asks for (`<exe>.runtimeconfig.json`).
fn runtime_needs(exe: &Path) -> Vec<(String, u32)> {
    let cfg = exe.with_extension("runtimeconfig.json");
    let Ok(data) = std::fs::read(&cfg) else { return Vec::new() };
    let Ok(v) = serde_json::from_slice::<Value>(&data) else { return Vec::new() };
    let o = &v["runtimeOptions"];
    let list: Vec<&Value> = match (o.get("framework"), o.get("frameworks")) {
        (Some(f), _) => vec![f],
        (None, Some(Value::Array(a))) => a.iter().collect(),
        _ => Vec::new(),
    };
    list.iter()
        .filter_map(|f| {
            let name = f["name"].as_str()?.to_string();
            let major = f["version"].as_str()?.split('.').next()?.parse().ok()?;
            Some((name, major))
        })
        .collect()
}

fn runtime_title(framework: &str, major: u32) -> String {
    match framework {
        "Microsoft.WindowsDesktop.App" => format!(".NET Desktop Runtime {major} x64"),
        "Microsoft.AspNetCore.App" => format!("ASP.NET Core Runtime {major}"),
        _ => format!(".NET Runtime {major} x64"),
    }
}

/// Requirement checks: (Russian names, problems).
fn check_requires(reqs: &[Require], input: &DetectInput, exe: Option<&Path>) -> (Vec<String>, Vec<String>) {
    let mut names = Vec::new();
    let mut problems = Vec::new();
    for r in reqs {
        names.push(r.name.clone());
        match r.kind.as_str() {
            "mod" => {
                let hit = |m: &&ModSnap| {
                    r.nexus_mod_id.is_some_and(|id| m.nexus_id == Some(id))
                        || r.r#match.iter().any(|w| fold_case(&m.name).contains(&fold_case(w).into_owned()))
                };
                let enabled = input.mods.iter().filter(|m| m.enabled).find(hit);
                if enabled.is_none() {
                    match input.mods.iter().find(hit) {
                        Some(m) => problems.push(format!("мод «{}» ({}) выключен", r.name, m.name)),
                        None => problems.push(format!("нет мода «{}»", r.name)),
                    }
                }
            }
            "dotnetSdk" => {
                let min = r.min.unwrap_or(5);
                if !input.programs.sdk_majors().iter().any(|&m| m >= min) {
                    let rts = input.programs.runtime_majors("Microsoft.NETCore.App");
                    let have = if rts.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " (на ПК только среды выполнения {})",
                            rts.iter().map(u32::to_string).collect::<Vec<_>>().join("/")
                        )
                    };
                    problems.push(format!("нужен .NET SDK {min} или новее{have}"));
                }
            }
            "dotnetRuntime" => {
                let (f, m) = (r.framework.as_deref().unwrap_or(""), r.major.unwrap_or(0));
                if !input.programs.has_runtime(f, m) {
                    problems.push(format!("нужен {}", r.name));
                }
            }
            "vcredist" if !input.programs.vcredist => problems.push(format!("нужен {}", r.name)),
            _ => {}
        }
    }
    if let Some(exe) = exe {
        for (f, m) in runtime_needs(exe) {
            let title = runtime_title(&f, m);
            if !names.contains(&title) {
                names.push(title.clone());
            }
            if !input.programs.has_runtime(&f, m) {
                problems.push(format!("нужен {title} (его просит {})", file_name_lower(exe)));
            }
        }
    }
    (names, problems)
}

/// Detects one tool.
pub fn detect_tool(reg: &Registry, spec: &ToolSpec, input: &DetectInput, in_mods: &[(String, String, PathBuf)]) -> Detected {
    let state: ToolState = input.store.tool(&spec.id);
    let exes: Vec<&CoreExecutable> = input
        .executables
        .iter()
        .filter(|e| !e.hide && mo2_matches(reg, spec, e))
        .collect();
    let mo2_live = exes.iter().find(|e| e.binary_exists).copied();
    let mo2_any = mo2_live.or(exes.first().copied());
    let mut problems = Vec::new();

    let existing = |p: &Option<String>| p.as_ref().map(PathBuf::from).filter(|p| p.is_file());
    let mut found: Option<(PathBuf, Source)> = None;
    if let Some(p) = existing(&state.user_path) {
        found = Some((p, Source::User));
    } else if let Some(p) = &state.user_path {
        problems.push(format!("выбранный файл {p} больше не существует"));
    }
    if found.is_none()
        && let Some(p) = existing(&state.installed_path)
    {
        found = Some((p, Source::Dxmod));
    }
    if found.is_none()
        && let Some(e) = mo2_live
    {
        found = Some((e.binary.clone(), Source::Mo2));
    }
    if found.is_none()
        && let Some(p) = find_in_tools(&input.tools_dir(), spec).into_iter().next()
    {
        found = Some((p, Source::Tools));
    }
    if found.is_none() {
        let enabled: HashSet<String> = input
            .mods
            .iter()
            .filter(|m| m.enabled)
            .map(|m| fold_case(&m.name).into_owned())
            .collect();
        let mut hits: Vec<&(String, String, PathBuf)> = in_mods.iter().filter(|(id, _, _)| *id == spec.id).collect();
        let rank = |p: &PathBuf| {
            let n = file_name_lower(p);
            spec.exe.iter().position(|e| fold_case(e) == n).unwrap_or(usize::MAX)
        };
        hits.sort_by_key(|(_, m, p)| (!enabled.contains(fold_case(m).as_ref()), rank(p)));
        if let Some((_, m, p)) = hits.first() {
            if !enabled.contains(fold_case(m).as_ref()) {
                problems.push(format!("мод «{m}» с программой выключен: VFS его не подключит"));
            }
            found = Some((p.clone(), Source::Mod));
        }
    }
    let mut extra_args = String::new();
    if found.is_none()
        && let Some(f) = &spec.fallback
        && let Some(base) = reg.get(&f.tool)
    {
        let d = detect_tool(reg, base, input, in_mods);
        if let (Some(exe), Some(src)) = (d.exe, d.source) {
            found = Some((exe, src));
        }
    }
    // Another tool's exe (picked by the user, installed by DXMod, or found above) runs in this
    // tool's mode with the fallback switches (SSEEdit64.exe -qac).
    if let (Some((p, _)), Some(f)) = (&found, &spec.fallback)
        && !is_exe_of(spec, p)
    {
        extra_args = f.add_args.clone();
    }
    if let Some(e) = mo2_any
        && !e.binary_exists
        && found.as_ref().is_none_or(|(p, _)| !same_path(p, &e.binary))
    {
        problems.push(format!(
            "в MO2 у «{}» указан {}, такого файла нет",
            e.title,
            e.binary.display()
        ));
    }

    let (exe, source) = match &found {
        Some((p, s)) => (Some(p.clone()), Some(*s)),
        None => (None, None),
    };
    let in_mod = exe.as_deref().and_then(|p| input.mod_of(p));
    let version = exe.as_deref().and_then(|p| read_version(spec, p, in_mod));
    let title = mo2_any.map(|e| e.title.clone()).unwrap_or_else(|| spec.default_title.clone());
    // The MO2 entry's arguments and folder belong to its exe; another exe of the same tool keeps
    // the arguments (the user's), not a working folder that was set for the other copy.
    let user_args = {
        let mut a = mo2_any.map(|e| e.arguments.clone()).unwrap_or_default();
        if !extra_args.is_empty() && !args::has_flag(&a, &extra_args) {
            a = format!("{extra_args} {a}").trim().to_string();
        }
        a
    };
    let working_dir = mo2_any
        .filter(|e| exe.as_deref().is_some_and(|p| same_path(p, &e.binary)))
        .and_then(|e| e.working_directory.clone())
        .filter(|d| d.is_dir());
    let steam_app_id = mo2_any.and_then(|e| e.steam_app_id.clone());

    let output_dir = (spec.output_kind == "folder").then(|| input.output_dir(&spec.id));
    let built = match &exe {
        Some(p) => args::build(
            spec,
            p,
            &user_args,
            &ArgPaths {
                data: input.data_dir.clone(),
                game: input.game_dir.clone(),
                out: output_dir.clone(),
            },
        ),
        None => BuiltArgs {
            args: user_args.clone(),
            ..BuiltArgs::default()
        },
    };
    problems.extend(built.warnings.iter().cloned());

    // Output mod: the tool's own output folder (BodySlide, Pandora) when it is a mod, else the
    // profile's custom_overwrites entry of the title.
    let mut output_mod = input
        .custom_overwrites
        .iter()
        .find(|(t, _)| eq_fold(t, &title))
        .map(|(_, m)| m.clone());
    let mut output_from_tool = false;
    let mut needs_prepare = false;
    let cfg = exe.as_deref().and_then(|p| read_config(spec, p));
    if let Some(cfg) = &cfg {
        if cfg.unreadable {
            problems.push("не удалось прочитать настройки программы".into());
        }
        match spec.config.as_deref() {
            Some("bodyslide") => match &cfg.data {
                Some(d) if !same_path(d, &input.data_dir) => problems.push(format!(
                    "в настройках BodySlide папка Data — {}, а не Data сборки ({})",
                    d.display(),
                    input.data_dir.display()
                )),
                Some(_) => {}
                None => problems.push(
                    "в настройках BodySlide не задана папка Data: BodySlide возьмёт игру из \
                     реестра, а не Stock Game сборки"
                        .into(),
                ),
            },
            Some("pandora") => {
                if let Some(d) = &cfg.data
                    && !same_path(d, &input.data_dir)
                    && !same_path(d, &input.game_dir)
                {
                    problems.push(format!(
                        "в настройках Pandora (Settings.json) папка Data — {}, а не Data сборки; \
                         Pandora берёт её раньше аргумента --tesv",
                        d.display()
                    ));
                }
            }
            Some("synthesis") => {
                if let Some(d) = &cfg.data
                    && !same_path(d, &input.data_dir)
                {
                    problems.push(format!(
                        "в профиле Synthesis задана папка Data {}, а не Data сборки ({})",
                        d.display(),
                        input.data_dir.display()
                    ));
                }
                // Patchers built outside the VFS (DXMod's TEMP for Synthesis, see `synthesis`).
                let temp = input.tools_dir().join(DOTNET_DIR).join("temp");
                if let Some(dir) = exe.as_deref().and_then(Path::parent)
                    && let Some(st) = super::synthesis::patcher_state(dir, &temp)
                {
                    needs_prepare = super::synthesis::needs_prepare(&st);
                    problems.extend(super::synthesis::unprepared_problem(&st));
                }
            }
            _ => {}
        }
        // The tool's own output setting. For a `realOutput` generator (BodySlide, Pandora) it
        // lives in the tool's folder and is shared by every profile, while MO2 keeps the output
        // mod per profile: the profile's `custom_overwrites` choice wins (DXMod points the
        // setting at it before a run), and a setting naming a mod that is off in this profile
        // (another profile's output) is not used, so a run never writes into another profile's
        // output and never turns a mod on by itself.
        let custom = output_mod.is_some();
        if let Some(o) = &cfg.output
            && !same_path(o, &input.data_dir)
            && !(spec.real_output && same_path(o, &input.overwrite_dir))
        {
            match input.mod_of(o) {
                Some(_) if spec.real_output && custom => {}
                Some(m) if spec.real_output && !m.enabled => problems.push(format!(
                    "в настройках программы вывод указан в мод «{}», а в этом профиле он выключен \
                     (это вывод другого профиля): DXMod его не включает и запустит программу с выводом в \
                     overwrite; выберите мод вывода для этого профиля",
                    m.name
                )),
                Some(m) => {
                    output_mod = Some(m.name.clone());
                    output_from_tool = true;
                }
                None => problems.push(format!(
                    "программа пишет вывод в {} (её собственная настройка), не в мод сборки",
                    o.display()
                )),
            }
        }
    }
    if let Some(m) = &output_mod {
        match input.find_mod(m) {
            Some(x) if !x.enabled => problems.push(format!("мод для вывода «{m}» выключен")),
            Some(_) => {}
            // A missing output mod is created on the run (as setToolOutputMod would).
            None => {}
        }
    }
    let suggested_output = match &output_mod {
        Some(_) => None,
        None => {
            let matches = |m: &&ModSnap| {
                let n = fold_case(&m.name).into_owned();
                spec.output_match.iter().any(|w| n.contains(&fold_case(w).into_owned()))
            };
            input
                .mods
                .iter()
                .filter(|m| m.enabled)
                .find(matches)
                .or_else(|| input.mods.iter().find(matches))
                .map(|m| m.name.clone())
                .or_else(|| spec.suggested_output.clone())
        }
    };
    let (requires, req_problems) = check_requires(&spec.requires, input, exe.as_deref());
    problems.extend(req_problems);
    if spec.config.as_deref() == Some("synthesis")
        && let Some(o) = cfg.as_ref().and_then(|c| c.dotnet_override.clone())
        && !o.is_file()
    {
        problems.push(format!("в Synthesis указан dotnet {}, такого файла нет", o.display()));
    }
    Detected {
        id: spec.id.clone(),
        exe,
        source,
        mo2_title: mo2_any.map(|e| e.title.clone()),
        title,
        working_dir,
        steam_app_id,
        version,
        args: built,
        output_mod,
        output_from_tool,
        suggested_output,
        output_dir,
        problems,
        requires,
        last_run: state.last_run,
        needs_prepare,
    }
}

/// Detects every tool of the registry.
pub fn detect_all(reg: &Registry, input: &DetectInput) -> Vec<Detected> {
    let in_mods = find_in_mods(reg, &input.mods);
    let mut all: Vec<Detected> = reg.tools.iter().map(|t| detect_tool(reg, t, input, &in_mods)).collect();
    let shared: Vec<(usize, String)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            let m = d.output_mod.as_deref()?;
            let other = output_shared_with(reg, &all, &d.id, m)?;
            Some((i, shared_output_problem(reg, &d.id, &other.id, m)))
        })
        .collect();
    for (i, p) in shared {
        all[i].problems.push(p);
    }
    all
}

fn is_folder_tool(reg: &Registry, id: &str) -> bool {
    reg.get(id).is_some_and(|s| s.output_kind == "folder")
}

/// Another tool writing into `m`, the output mod of tool `id`, when one of the two is a `folder`
/// tool: before generating, a folder tool's run moves the mod's previous files aside, so the
/// other tool's output would leave the game with them (TexGen and DynDOLOD in one mod: DynDOLOD
/// would no longer see TexGen's output).
pub fn output_shared_with<'a>(reg: &Registry, detected: &'a [Detected], id: &str, m: &str) -> Option<&'a Detected> {
    detected.iter().find(|o| {
        o.id != id
            && o.output_mod.as_deref().is_some_and(|x| eq_fold(x, m))
            && (is_folder_tool(reg, id) || is_folder_tool(reg, &o.id))
    })
}

/// The Russian problem line of a shared output mod (see [`output_shared_with`]).
pub fn shared_output_problem(reg: &Registry, id: &str, other: &str, m: &str) -> String {
    let name = |t: &str| reg.get(t).map_or(t.to_string(), |s| s.name.clone());
    let (folder, rest) = if is_folder_tool(reg, id) { (id, other) } else { (other, id) };
    format!(
        "мод для вывода «{m}» общий с {}: {} перед каждой генерацией убирает прежние файлы этого мода, \
         и вывод {} пропал бы из игры — выберите для них разные моды",
        name(other),
        name(folder),
        name(rest)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_from_names_and_pe_strings() {
        assert_eq!(version_in_name("SSEEdit 4.1.5f").as_deref(), Some("4.1.5f"));
        assert_eq!(
            version_in_name("Pandora Behaviour Engine v4.4.0-beta").as_deref(),
            Some("4.4.0-beta")
        );
        assert_eq!(version_in_name("xEdit 4.0.4").as_deref(), Some("4.0.4"));
        assert_eq!(version_in_name("BodySlide and Outfit Studio"), None);
        assert_eq!(version_in_name("Synthesis"), None);
        assert_eq!(version_in_name("SSE Edit 3"), None, "a single number is not a version");
        assert_eq!(version_in_name("x64 build 1.2"), Some("1.2".into()));
        assert_eq!(
            clean_pe_version("4.4.0-beta+Branch.main.Sha.8a5a2018").as_deref(),
            Some("4.4.0-beta")
        );
        assert_eq!(clean_pe_version("4.1.5.0").as_deref(), Some("4.1.5"));
        assert_eq!(clean_pe_version("0.36.6+Branch.main").as_deref(), Some("0.36.6"));
        assert_eq!(clean_pe_version("5, 8, 2, 0").as_deref(), Some("5.8.2"));
        assert_eq!(clean_pe_version("beta"), None);
    }

    #[test]
    fn xml_tags() {
        let x = "<Config>\n  <GameDataPath>D:\\I\\Stock Game\\Data\\</GameDataPath>\n  <OutputDataPath></OutputDataPath>\n</Config>";
        assert_eq!(xml_tag(x, "GameDataPath").as_deref(), Some(r"D:\I\Stock Game\Data\"));
        assert_eq!(xml_tag(x, "OutputDataPath").as_deref(), Some(""));
        assert_eq!(xml_tag(x, "Nope"), None);
        assert_eq!(xml_tag("<a>R&amp;D</a>", "a").as_deref(), Some("R&D"));
    }
}
