//! «Автоперегенерация» (DXMod design note `docs\notes\auto-regen-design.md`): the pure parts —
//! what a generator really reads, its logs, and the hashing of its inputs. Nothing here touches
//! the disk except [`world_facts_file`] (reads one plugin).
//!
//! - **Units** ([`unit_hash`]): FNV-1a 64 over the sorted `(folded relative path, size, mtime ns,
//!   provider)` of the winning files of one input, so an edit inside a mod, a new provider or a
//!   removed file all change it.
//! - **Pandora 4.4.0-beta** (source at tag `v4.4.0-beta`): a patch folder
//!   `Nemesis_Engine\mod\<code>` counts only with `info.ini`, `Pandora_Engine\mod\<code>` only with
//!   `info.xml` (`FileBasedModInfoProvider`); the selection is `ActiveMods.json`; an FNIS list
//!   counts only together with its behaviour graph ([`pair_fnis_lists`], `FNISParser.cs`);
//!   `Engine.log` names what was built ([`parse_engine_log`]).
//! - **BodySlide**: slider sets of a project ([`parse_osp`]), `BuildSelection.xml`,
//!   `Log_BS.txt` sessions ([`parse_log_bs`]), the command line of 5.8.2 and 6.1.0
//!   ([`bodyslide_args`], `BodySlideApp.h` `g_cmdLineDesc`).
//! - **xLODGen / DynDOLOD** logs ([`parse_lod_log`]): the plugins of a run.
//! - **Synthesis** logs ([`parse_synthesis_log`]): the load order of a run and its export.
//! - **Plugins**: top groups and the `WRLD` group facts (exterior `REFR`/`ACHR`, `LAND`, `CELL`).

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

// ------------------------------------------------------------------------------ hashing

/// FNV-1a 64 (the same function as the preflight cache keys).
#[derive(Debug, Clone, Copy)]
pub struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub fn new() -> Fnv {
        Fnv::default()
    }

    pub fn write(&mut self, data: &[u8]) {
        for &b in data {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub fn write_u64(&mut self, v: u64) {
        self.write(&v.to_le_bytes());
    }

    pub fn finish(&self) -> u64 {
        self.0
    }
}

/// One file of a unit: folded relative path, size, mtime (ns since 1970), the providing origin
/// (folded mod name, or `data` for the game's Data).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnitFile<'a> {
    pub folded: &'a str,
    pub size: u64,
    pub mtime: u64,
    pub provider: &'a str,
}

/// The hash of a unit: its files sorted, each `(path, size, mtime, provider)`.
pub fn unit_hash(files: &[UnitFile<'_>]) -> u64 {
    let mut v: Vec<&UnitFile<'_>> = files.iter().collect();
    v.sort();
    let mut h = Fnv::new();
    h.write_u64(v.len() as u64);
    for f in v {
        h.write(f.folded.as_bytes());
        h.write(&[0]);
        h.write_u64(f.size);
        h.write_u64(f.mtime);
        h.write(f.provider.as_bytes());
        h.write(&[1]);
    }
    h.finish()
}

/// Lower case with `/` as `\`.
fn fold(s: &str) -> String {
    s.replace('/', "\\").to_lowercase()
}

// ------------------------------------------------------------------------------ Pandora

/// Which engine folder a patch lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PatchEngine {
    /// `Nemesis_Engine\mod\<code>` (needs `info.ini`).
    Nemesis,
    /// `Pandora_Engine\mod\<code>` (needs `info.xml`).
    Pandora,
}

/// `(engine, code, path inside the code folder)` of a folded Data-relative path under
/// `nemesis_engine\mod\<code>\` or `pandora_engine\mod\<code>\`.
pub fn patch_path(folded: &str) -> Option<(PatchEngine, &str, &str)> {
    let mut it = folded.splitn(4, '\\');
    let engine = match it.next()? {
        "nemesis_engine" => PatchEngine::Nemesis,
        "pandora_engine" => PatchEngine::Pandora,
        _ => return None,
    };
    if it.next()? != "mod" {
        return None;
    }
    let code = it.next()?;
    let inner = it.next()?;
    (!code.is_empty() && !inner.is_empty()).then_some((engine, code, inner))
}

/// The file that makes a code folder a patch (`FileBasedModInfoProvider.GetInstalledMods`).
pub fn is_patch_info(engine: PatchEngine, inner: &str) -> bool {
    match engine {
        PatchEngine::Nemesis => inner == "info.ini",
        PatchEngine::Pandora => inner == "info.xml",
    }
}

/// `name=` of a Nemesis `info.ini`.
pub fn info_ini_name(text: &str) -> Option<String> {
    text.trim_start_matches('\u{feff}').lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim().eq_ignore_ascii_case("name") && !v.trim().is_empty()).then(|| v.trim().to_string())
    })
}

/// `<name>` of a Pandora `info.xml`.
pub fn info_xml_name(text: &str) -> Option<String> {
    xml_text(text, "name").filter(|n| !n.is_empty())
}

/// The text of the first `<tag>…</tag>` (any attributes; entities `&amp; &lt; &gt; &quot; &apos;`).
fn xml_text(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let mut rest = text;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if after.starts_with(['>', ' ', '\t', '\r', '\n']) {
            let gt = after.find('>')?;
            if after[..gt].ends_with('/') {
                return Some(String::new());
            }
            let body = &after[gt + 1..];
            let end = body.find(&format!("</{tag}>"))?;
            return Some(unescape(body[..end].trim()));
        }
        rest = after;
    }
    None
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The value of attribute `name` in an XML start tag body.
fn attr(tag_body: &str, name: &str) -> Option<String> {
    let mut rest = tag_body;
    let key = format!("{name}=\"");
    while let Some(i) = rest.find(&key) {
        let before = rest[..i].chars().last();
        let after = &rest[i + key.len()..];
        if before.is_none_or(|c| c.is_whitespace()) {
            let end = after.find('"')?;
            return Some(unescape(&after[..end]));
        }
        rest = after;
    }
    None
}

/// One entry of `ActiveMods.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveEntry {
    /// Lower case (Pandora compares codes case-insensitively).
    pub code: String,
    pub active: bool,
    pub priority: i64,
}

/// `ActiveMods.json` (`[{"code", "active", "priority"}]`); `None` when it is not that.
pub fn parse_active_mods(text: &str) -> Option<Vec<ActiveEntry>> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let arr = v.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for e in arr {
        let code = e["code"].as_str()?.to_lowercase();
        out.push(ActiveEntry {
            code,
            active: e["active"].as_bool().unwrap_or(false),
            priority: e["priority"].as_i64().unwrap_or(0),
        });
    }
    Some(out)
}

/// `ActiveMods.json` with `codes` appended as `{code, active: true, priority: max+1, …}` (what
/// the owner's assistant did by hand on 12.11). Codes already listed are left as they are (an
/// `active: false` entry is the owner's choice). Written with 2-space indentation like Pandora's
/// own writer; `None` when the text is not an `ActiveMods.json` or nothing is added.
pub fn append_active_mods(text: &str, codes: &[String]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let arr = v.as_array()?;
    // (code as written, active, priority): Pandora's entries have exactly these keys, in this order.
    let mut rows: Vec<(String, bool, i64)> = Vec::with_capacity(arr.len() + codes.len());
    for e in arr {
        rows.push((e["code"].as_str()?.to_string(), e["active"].as_bool().unwrap_or(false), e["priority"].as_i64().unwrap_or(0)));
    }
    let listed: HashSet<String> = rows.iter().map(|r| r.0.to_lowercase()).collect();
    let mut prio = rows.iter().map(|r| r.2).max().unwrap_or(0);
    let mut added = false;
    for c in codes {
        if listed.contains(&c.to_lowercase()) || rows.iter().any(|r| r.0.eq_ignore_ascii_case(c)) {
            continue;
        }
        prio += 1;
        rows.push((c.clone(), true, prio));
        added = true;
    }
    if !added {
        return None;
    }
    let body: Vec<String> = rows
        .iter()
        .map(|(c, a, p)| {
            format!(
                "  {{\n    \"code\": {},\n    \"active\": {a},\n    \"priority\": {p}\n  }}",
                serde_json::Value::String(c.clone())
            )
        })
        .collect();
    Some(format!("[\n{}\n]", body.join(",\n")))
}

/// What `Engine.log` says about a build.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EngineLog {
    /// `Skyrim Patcher 4.4.0-beta` → `4.4.0-beta`.
    pub version: Option<String>,
    /// `Pandora Mod N : <name> - v.<version>` → `<name>` (in log order).
    pub patches: Vec<String>,
    /// `FNIS Mod N : FNIS_<f>_List` → `fnis_<f>_list` (lower case, list file stems).
    pub fnis: Vec<String>,
    /// `FATAL` / `ERROR` lines (first 5).
    pub fatal: Vec<String>,
    pub fatal_count: usize,
    pub warnings: usize,
}

/// Reads `Engine.log` of a Pandora run.
pub fn parse_engine_log(text: &str) -> EngineLog {
    let mut out = EngineLog::default();
    for l in text.lines() {
        let l = l.trim_end();
        if let Some(rest) = l.strip_prefix("INFO : Pandora Mod ") {
            if let Some((_, name)) = rest.split_once(" : ") {
                let name = match name.rfind(" - v.") {
                    Some(i) => &name[..i],
                    None => name,
                };
                out.patches.push(name.trim().to_string());
            }
        } else if let Some(rest) = l.strip_prefix("INFO : FNIS Mod ") {
            if let Some((_, name)) = rest.split_once(" : ") {
                out.fnis.push(name.trim().to_lowercase());
            }
        } else if let Some(v) = l.strip_prefix("INFO : Skyrim Patcher ") {
            out.version = Some(v.trim().to_string());
        } else if l.starts_with("FATAL") || l.starts_with("ERROR") {
            out.fatal_count += 1;
            if out.fatal.len() < 5 {
                out.fatal.push(l.chars().take(240).collect());
            }
        } else if l.starts_with("WARN") {
            out.warnings += 1;
        }
    }
    out
}

/// A vanilla behaviour project Pandora loads from its own templates (`vanilla_projectpaths.txt`
/// of 4.4.0-beta, 49 projects): its folder under `meshes\` (lower case), the identifier, and the
/// name of its behaviour folder (`project.BehaviorFile.InputHandle.Directory.Name`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PandoraProject {
    pub dir: &'static str,
    pub id: &'static str,
    pub behaviors: &'static str,
}

/// The 49 vanilla projects of Pandora 4.4.0-beta (`Pandora_Engine\Skyrim\Template\
/// vanilla_projectpaths.txt`; behaviour folders from the template: `behaviors` everywhere except
/// `canine\behaviors wolf` of the wolf).
pub const PANDORA_PROJECTS: [PandoraProject; 49] = {
    const fn p(dir: &'static str, id: &'static str) -> PandoraProject {
        PandoraProject { dir, id, behaviors: "behaviors" }
    }
    [
        p("actors\\atronachflame", "atronachflame"),
        p("actors\\atronachfrost", "atronachfrostproject"),
        p("actors\\atronachstorm", "atronachstormproject"),
        p("actors\\bear", "bearproject"),
        p("actors\\canine", "dogproject"),
        PandoraProject { dir: "actors\\canine", id: "wolfproject", behaviors: "behaviors wolf" },
        p("actors\\character", "defaultfemale"),
        p("actors\\character", "defaultmale"),
        p("actors\\character\\_1stperson", "firstperson"),
        p("actors\\chaurus", "chaurusproject"),
        p("actors\\cow", "highlandcowproject"),
        p("actors\\deer", "deerproject"),
        p("actors\\dlc01\\chaurusflyer", "chaurusflyer"),
        p("actors\\dlc01\\vampirebrute", "vampirebruteproject"),
        p("actors\\dlc02\\benthiclurker", "benthiclurkerproject"),
        p("actors\\dlc02\\boarriekling", "boarproject"),
        p("actors\\dlc02\\dwarvenballistacenturion", "ballistacenturion"),
        p("actors\\dlc02\\hmdaedra", "hmdaedra"),
        p("actors\\dlc02\\netch", "netchproject"),
        p("actors\\dlc02\\riekling", "rieklingproject"),
        p("actors\\dlc02\\scrib", "scribproject"),
        p("actors\\dragon", "dragonproject"),
        p("actors\\dragonpriest", "dragon_priest"),
        p("actors\\draugr", "draugrproject"),
        p("actors\\draugr", "draugrskeletonproject"),
        p("actors\\dwarvenspherecenturion", "spherecenturion"),
        p("actors\\dwarvenspider", "dwarvenspidercenturionproject"),
        p("actors\\dwarvensteamcenturion", "steamproject"),
        p("actors\\falmer", "falmerproject"),
        p("actors\\frostbitespider", "frostbitespiderproject"),
        p("actors\\giant", "giantproject"),
        p("actors\\goat", "goatproject"),
        p("actors\\hagraven", "hagravenproject"),
        p("actors\\horker", "horkerproject"),
        p("actors\\horse", "horseproject"),
        p("actors\\icewraith", "icewraithproject"),
        p("actors\\mammoth", "mammothproject"),
        p("actors\\mudcrab", "mudcrabproject"),
        p("actors\\sabrecat", "sabrecatproject"),
        p("actors\\skeever", "skeeverproject"),
        p("actors\\slaughterfish", "slaughterfishproject"),
        p("actors\\spriggan", "spriggan"),
        p("actors\\troll", "trollproject"),
        p("actors\\vampirelord", "vampirelord"),
        p("actors\\werewolfbeast", "werewolfbeastproject"),
        p("actors\\wisp", "wispproject"),
        p("actors\\witchlight", "witchlightproject"),
        p("actors\\ambient\\chicken", "chickenproject"),
        p("actors\\ambient\\hare", "hareproject"),
    ]
};

/// An FNIS list that Pandora takes: the list and the graph it needs, both folded paths relative
/// to Data (`meshes\…`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FnisPair {
    pub list: String,
    pub graph: String,
    /// The mod folder name `<f>` (`animations\<f>\`), lower case.
    pub folder: String,
    /// `meshes\<project dir>`.
    pub project_dir: String,
    /// The creature name the pair was found with (`None` for humans).
    pub creature: Option<String>,
}

impl FnisPair {
    /// Stable unit id, one per list FILE: `fnis:<project dir below meshes\actors>:<f>:<creature>`
    /// (`human` for the humanoid lists), e.g. `fnis:character:wvlwerewolf:human`,
    /// `fnis:canine:babomotiondata:dog` next to `fnis:canine:babomotiondata:wolf` — one folder
    /// may hold a list per creature, and each is its own input.
    pub fn id(&self) -> String {
        let d = self
            .project_dir
            .strip_prefix("meshes\\actors\\")
            .unwrap_or(&self.project_dir)
            .replace('\\', "/");
        format!("fnis:{d}:{}:{}", self.folder, self.creature.as_deref().unwrap_or("human"))
    }

    /// The list name as `Engine.log` prints it, lower case (`fnis_<f>_list`).
    pub fn log_name(&self) -> String {
        self.list.rsplit('\\').next().unwrap_or("").trim_end_matches(".txt").to_string()
    }
}

/// Which FNIS lists Pandora 4.4.0-beta takes (`FNISParser.ScanProjectAnimations`): `lists` are the
/// folded Data paths of every `FNIS_*_List.txt` the virtual Data shows, `exists` says whether a
/// folded path is there. For every project, every `animations\<f>` folder is tried:
/// - humans (`defaultmale`, `defaultfemale`): `FNIS_<f>_List.txt` and
///   `<behaviors>\FNIS_<f>_Behavior.hkx`;
/// - creatures, with the creature name = the project's folder name, then its identifier without
///   `project`: `FNIS_<f>_<c>_List.txt` and `FNIS_<c>_Behavior.hkx` or `FNIS_<f>_<c>_Behavior.hkx`.
///
/// Returns the pairs (one per list, the first project that takes it) and the lists no project
/// takes (Pandora logs `FAILED` for them; they never make the output stale).
pub fn pair_fnis_lists(lists: &[String], exists: &dyn Fn(&str) -> bool) -> (Vec<FnisPair>, Vec<String>) {
    let mut taken: HashMap<String, FnisPair> = HashMap::new();
    // Lists grouped by their `meshes\<dir>\animations\<f>` folder.
    let mut by_folder: HashMap<(String, String), Vec<&String>> = HashMap::new();
    for l in lists {
        let Some(rest) = l.strip_prefix("meshes\\") else { continue };
        let parts: Vec<&str> = rest.split('\\').collect();
        if parts.len() < 4 || parts[parts.len() - 3] != "animations" {
            continue;
        }
        let dir = parts[..parts.len() - 3].join("\\");
        let f = parts[parts.len() - 2].to_string();
        by_folder.entry((dir, f)).or_default().push(l);
    }
    let humanoid = |id: &str| id == "defaultmale" || id == "defaultfemale";
    for p in PANDORA_PROJECTS.iter() {
        let base = format!("meshes\\{}", p.dir);
        let behaviors = format!("{base}\\{}", p.behaviors);
        let mut keys: Vec<&(String, String)> = by_folder.keys().filter(|(d, _)| d == p.dir).collect();
        keys.sort();
        for key in keys {
            let f = &key.1;
            let anim = format!("{base}\\animations\\{f}");
            if humanoid(p.id) {
                let list = format!("{anim}\\fnis_{f}_list.txt");
                let graph = format!("{behaviors}\\fnis_{f}_behavior.hkx");
                if exists(&list) && exists(&graph) && !taken.contains_key(&list) {
                    taken.insert(
                        list.clone(),
                        FnisPair { list, graph, folder: f.clone(), project_dir: base.clone(), creature: None },
                    );
                }
                continue;
            }
            let pseudo = p.dir.rsplit('\\').next().unwrap_or(p.dir).to_string();
            let short = p.id.replace("project", "");
            for c in [pseudo, short] {
                let list = format!("{anim}\\fnis_{f}_{c}_list.txt");
                if !exists(&list) {
                    continue;
                }
                let g1 = format!("{behaviors}\\fnis_{c}_behavior.hkx");
                let g2 = format!("{behaviors}\\fnis_{f}_{c}_behavior.hkx");
                let graph = if exists(&g1) {
                    g1
                } else if exists(&g2) {
                    g2
                } else {
                    continue;
                };
                if !taken.contains_key(&list) {
                    taken.insert(
                        list.clone(),
                        FnisPair { list, graph, folder: f.clone(), project_dir: base.clone(), creature: Some(c) },
                    );
                }
                break;
            }
        }
    }
    let mut pairs: Vec<FnisPair> = taken.into_values().collect();
    pairs.sort_by(|a, b| a.list.cmp(&b.list));
    let mut rejected: Vec<String> = lists
        .iter()
        .filter(|l| !pairs.iter().any(|p| &p.list == *l))
        .cloned()
        .collect();
    rejected.sort();
    rejected.dedup();
    (pairs, rejected)
}

/// What an FNIS list says: its animations (lines with a `.hkx`, comments `'` left out) and the
/// alternate-animation prefix (`AAprefix <p>`; Pandora copies those animations into its output).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FnisFacts {
    pub animations: usize,
    pub aa_prefix: Option<String>,
    pub aa_sets: usize,
}

pub fn fnis_list_facts(text: &str) -> FnisFacts {
    let mut f = FnisFacts::default();
    for l in text.lines() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('\'') {
            continue;
        }
        let low = t.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("aaprefix") {
            f.aa_prefix = rest.split_whitespace().next().map(str::to_string);
            continue;
        }
        if low.starts_with("aaset") {
            f.aa_sets += 1;
            continue;
        }
        if low.split_whitespace().any(|w| w.ends_with(".hkx")) {
            f.animations += 1;
        }
    }
    f
}

/// Whether `PreviousOutput.txt` (absolute paths) lists files outside `instance` — an output that
/// came with the modpack (the author's paths). `false` for an empty list.
pub fn previous_output_foreign(text: &str, instance: &Path) -> bool {
    let inst = fold(&instance.display().to_string());
    let inst = inst.trim_end_matches('\\');
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .any(|l| !fold(l).starts_with(&format!("{inst}\\")))
}

// ---------------------------------------------------------------------------- BodySlide

/// A slider set of a BodySlide project (`.osp`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OspSet {
    pub name: String,
    pub data_folder: String,
    pub source_file: String,
    /// `OutputPath` (as written, `\`).
    pub output_path: String,
    pub output_file: String,
    pub gen_weights: bool,
    /// Every `DataFolder` the set reads (its own and those of its shapes), as written.
    pub data_folders: Vec<String>,
}

impl OspSet {
    /// `<OutputPath>\<OutputFile>` folded, without `_0/_1.nif` (the files BodySlide writes).
    pub fn output(&self) -> Option<String> {
        let p = self.output_path.replace('/', "\\");
        let p = p.trim_matches('\\');
        (!p.is_empty() && !self.output_file.is_empty()).then(|| fold(&format!("{p}\\{}", self.output_file)))
    }
}

/// The slider sets of an `.osp`.
pub fn parse_osp(text: &str) -> Vec<OspSet> {
    let mut out = Vec::new();
    for chunk in text.split("<SliderSet").skip(1) {
        let Some(gt) = chunk.find('>') else { continue };
        let head = &chunk[..gt];
        let body = match chunk.find("</SliderSet>") {
            Some(e) => &chunk[..e],
            None => chunk,
        };
        let mut s = OspSet { name: attr(head, "name").unwrap_or_default(), ..OspSet::default() };
        s.data_folder = xml_text(body, "DataFolder").unwrap_or_default();
        s.source_file = xml_text(body, "SourceFile").unwrap_or_default();
        s.output_path = xml_text(body, "OutputPath").unwrap_or_default();
        s.output_file = xml_text(body, "OutputFile").unwrap_or_default();
        s.gen_weights = ["<OutputFile", "<OutputPath"].iter().any(|t| {
            body.find(t).is_some_and(|i| {
                let h = &body[i..];
                let e = h.find('>').unwrap_or(h.len());
                attr(&h[..e], "GenWeights").is_some_and(|v| v.eq_ignore_ascii_case("true"))
            })
        });
        let mut folders = vec![s.data_folder.clone()];
        let mut rest = body;
        while let Some(i) = rest.find("<Shape") {
            let h = &rest[i..];
            let e = h.find('>').unwrap_or(h.len());
            if let Some(df) = attr(&h[..e], "DataFolder") {
                folders.push(df);
            }
            rest = &h[e..];
        }
        folders.retain(|f| !f.trim().is_empty());
        folders.sort_by_key(|f| f.to_lowercase());
        folders.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        s.data_folders = folders;
        if !s.name.is_empty() {
            out.push(s);
        }
    }
    out
}

/// `BuildSelection.xml`: saved choices of BodySlide.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildSelection {
    /// Folded output path (`meshes\…\file`, no extension) → the chosen set.
    pub outputs: HashMap<String, String>,
    pub zaps: usize,
}

pub fn parse_build_selection(text: &str) -> BuildSelection {
    let mut b = BuildSelection::default();
    let mut rest = text;
    while let Some(i) = rest.find("<OutputChoice") {
        let h = &rest[i..];
        let e = h.find('>').unwrap_or(h.len());
        if let (Some(p), Some(c)) = (attr(&h[..e], "path"), attr(&h[..e], "choice")) {
            b.outputs.insert(fold(p.trim_matches('\\')), c);
        }
        rest = &h[e..];
    }
    b.zaps = text.matches("<ZapChoice").count();
    b
}

/// A local time without a zone (logs of BodySlide and xLODGen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalStamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

fn month_of(s: &str) -> Option<u32> {
    let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    m.iter().position(|x| s.to_ascii_lowercase().starts_with(x)).map(|i| i as u32 + 1)
}

/// How a BodySlide build session went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BsBuildKind {
    /// `--groupbuild` (5.8.2): «All group build sets processed successfully!»
    Group,
    /// 6.1.0 `--build`: «All command-line build sets processed successfully!»
    CommandLine,
    /// Batch Build from the window.
    Batch,
}

/// One session of `Log_BS.txt` that built something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BsSession {
    /// The `[#Log …]` header (local time).
    pub started: Option<LocalStamp>,
    /// The time of the build line (`[HH:MM:SS]`, the session's day).
    pub build_at: Option<LocalStamp>,
    /// `Custom Path = <dir>` of «Started batch build» (none: `OutputDataPath`).
    pub custom_path: Option<String>,
    /// `Processing '<set>'`.
    pub sets: Vec<String>,
    pub success: bool,
    pub kind: Option<BsBuildKind>,
    /// `Failed to build '<set>': <reason>` (6.1.0) and «The following sets failed» (5.8.2).
    pub failed: Vec<String>,
}

/// The build sessions of `Log_BS.txt` (sessions without a build are left out), oldest first.
pub fn parse_log_bs(text: &str) -> Vec<BsSession> {
    let mut out = Vec::new();
    let mut cur: Option<BsSession> = None;
    let mut day: Option<LocalStamp> = None;
    let flush = |cur: &mut Option<BsSession>, out: &mut Vec<BsSession>| {
        if let Some(s) = cur.take()
            && (s.custom_path.is_some() || !s.sets.is_empty() || s.kind.is_some())
        {
            out.push(s);
        }
    };
    for raw in text.lines() {
        let l = raw.trim_start_matches('\u{feff}').trim_end();
        if let Some(h) = l.strip_prefix("[#Log ").and_then(|h| h.strip_suffix(']')) {
            flush(&mut cur, &mut out);
            // `Sun Nov  1 23:38:27 2026`
            let w: Vec<&str> = h.split_whitespace().collect();
            day = (|| {
                let month = month_of(w.get(1)?)?;
                let d: u32 = w.get(2)?.parse().ok()?;
                let t: Vec<u32> = w.get(3)?.split(':').filter_map(|x| x.parse().ok()).collect();
                let y: i32 = w.get(4)?.parse().ok()?;
                (t.len() == 3).then_some(LocalStamp { year: y, month, day: d, hour: t[0], minute: t[1], second: t[2] })
            })();
            cur = Some(BsSession {
                started: day,
                build_at: None,
                custom_path: None,
                sets: Vec::new(),
                success: false,
                kind: None,
                failed: Vec::new(),
            });
            continue;
        }
        let Some(s) = cur.as_mut() else { continue };
        let at = l.strip_prefix('[').and_then(|r| r.get(..8)).and_then(|t| {
            let p: Vec<u32> = t.split(':').filter_map(|x| x.parse().ok()).collect();
            (p.len() == 3).then(|| LocalStamp { hour: p[0], minute: p[1], second: p[2], ..day.unwrap_or(LocalStamp { year: 0, month: 0, day: 0, hour: 0, minute: 0, second: 0 }) })
        });
        if let Some(i) = l.find("Started batch build with options: ") {
            let opts = &l[i + "Started batch build with options: ".len()..];
            s.custom_path = opts
                .strip_prefix("Custom Path = ")
                .map(|r| r.split(", Cleaning =").next().unwrap_or(r).trim().to_string())
                .filter(|p| !p.is_empty());
            s.build_at = at;
            s.kind.get_or_insert(BsBuildKind::Batch);
        } else if let Some(i) = l.find("Processing '") {
            let r = &l[i + "Processing '".len()..];
            if let Some(e) = r.rfind("' (") {
                s.sets.push(r[..e].to_string());
            }
        } else if l.contains("All group build sets processed successfully!") {
            s.success = true;
            s.kind = Some(BsBuildKind::Group);
            s.build_at = s.build_at.or(at);
        } else if l.contains("All command-line build sets processed successfully!") {
            s.success = true;
            s.kind = Some(BsBuildKind::CommandLine);
            s.build_at = s.build_at.or(at);
        } else if l.contains("All sets processed successfully!") {
            s.success = true;
            s.build_at = s.build_at.or(at);
        } else if let Some(i) = l.find("Failed to build '") {
            let r = &l[i + "Failed to build '".len()..];
            s.failed.push(r.split("':").next().unwrap_or(r).to_string());
        } else if l.contains("sets failed") {
            s.failed.push(l.to_string());
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// `SliderGroups\<file>.xml` with one group (the owner's own recipe pattern, §1.4).
pub fn slider_group_xml(group: &str, members: &[String]) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<SliderGroups>\n");
    s.push_str(&format!("    <Group name=\"{}\">\n", escape(group)));
    for m in members {
        s.push_str(&format!("        <Member name=\"{}\"/>\n", escape(m)));
    }
    s.push_str("    </Group>\n</SliderGroups>\n");
    s
}

/// Groups of a `SliderGroups\*.xml`: `(group, members)`.
pub fn parse_slider_groups(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for chunk in text.split("<Group").skip(1) {
        let Some(gt) = chunk.find('>') else { continue };
        let Some(name) = attr(&chunk[..gt], "name") else { continue };
        let body = chunk.split("</Group>").next().unwrap_or(chunk);
        let mut members = Vec::new();
        let mut rest = body;
        while let Some(i) = rest.find("<Member") {
            let h = &rest[i..];
            let e = h.find('>').unwrap_or(h.len());
            if let Some(m) = attr(&h[..e], "name") {
                members.push(m);
            }
            rest = &h[e..];
        }
        out.push((name, members));
    }
    out
}

/// Presets of a `SliderPresets\*.xml`: `(name, body set, groups)`.
pub fn parse_slider_presets(text: &str) -> Vec<(String, Option<String>, Vec<String>)> {
    let mut out = Vec::new();
    for chunk in text.split("<Preset ").skip(1) {
        let Some(gt) = chunk.find('>') else { continue };
        let Some(name) = attr(&format!(" {}", &chunk[..gt]), "name") else { continue };
        let set = attr(&format!(" {}", &chunk[..gt]), "set");
        let body = chunk.split("</Preset>").next().unwrap_or(chunk);
        let mut groups = Vec::new();
        let mut rest = body;
        while let Some(i) = rest.find("<Group") {
            let h = &rest[i..];
            let e = h.find('>').unwrap_or(h.len());
            if let Some(g) = attr(&h[..e], "name") {
                groups.push(g);
            }
            rest = &h[e..];
        }
        out.push((name, set, groups));
    }
    out
}

/// What BodySlide is told to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BsTarget {
    /// 5.8.2: `--groupbuild "<group>"`.
    Group(String),
    /// 6.1.0: `--build "<set1>,<set2>"`.
    Sets(Vec<String>),
}

/// The command line of a BodySlide build (`BodySlideApp.h` `g_cmdLineDesc` of v5.8.2 / v6.1.0):
/// `--groupbuild "<g>"` or `--build "<sets>"`, `--targetdir "<dir>"` (no trailing `\`: BodySlide
/// adds the separator and `\"` would escape the quote), `--preset "<preset>"`, `--trimorphs`, and
/// on 6.x `--quiet` (no dialogs).
pub fn bodyslide_args(major: u32, target: &BsTarget, target_dir: &Path, preset: &str, morphs: bool) -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('"', ""));
    let dir = target_dir.display().to_string();
    let dir = dir.trim_end_matches(['\\', '/']);
    let mut a = match target {
        BsTarget::Group(g) => format!("--groupbuild {}", q(g)),
        BsTarget::Sets(v) => format!("--build {}", q(&v.join(","))),
    };
    a.push_str(&format!(" --targetdir {} --preset {}", q(dir), q(preset)));
    if morphs {
        a.push_str(" --trimorphs");
    }
    if major >= 6 {
        a.push_str(" --quiet");
    }
    a
}

// --------------------------------------------------------------------------- LOD tools

/// What an xEdit-based LOD tool's log (xLODGen `SSELODGen_log.txt`, DynDOLOD) says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LodLog {
    /// The first line (`SSELODGen 4.1.5g … starting session 2026-09-11 14:33:34`).
    pub tool_line: Option<String>,
    pub started: Option<LocalStamp>,
    /// Plugins of the run (`Background Loader: loading "X"`, `.esm/.esp/.esl` only), in order.
    pub plugins: Vec<String>,
    /// «LOD generation done.» (xLODGen) / «completed successfully» (DynDOLOD).
    pub done: bool,
    /// The first `Output:` folder.
    pub output: Option<String>,
}

/// Reads the LAST session of a LOD tool's log.
pub fn parse_lod_log(text: &str) -> LodLog {
    // The last session starts at the last «starting session» line.
    let start = text.rfind("starting session").map(|i| text[..i].rfind('\n').map_or(0, |n| n + 1)).unwrap_or(0);
    let text = &text[start..];
    let mut out = LodLog::default();
    for (i, l) in text.lines().enumerate() {
        let l = l.trim_end();
        if i == 0 && l.contains("starting session") {
            out.tool_line = Some(l.to_string());
            out.started = l.split("starting session").nth(1).and_then(|r| {
                let r = r.trim();
                let (d, t) = r.split_once(' ')?;
                let d: Vec<u32> = d.split('-').filter_map(|x| x.parse().ok()).collect();
                let t: Vec<u32> = t.trim().split(':').filter_map(|x| x.parse().ok()).collect();
                (d.len() == 3 && t.len() == 3).then(|| LocalStamp {
                    year: d[0] as i32,
                    month: d[1],
                    day: d[2],
                    hour: t[0],
                    minute: t[1],
                    second: t[2],
                })
            });
        }
        if let Some(r) = l.split("Background Loader: loading \"").nth(1)
            && let Some(name) = r.split('"').next()
        {
            let low = name.to_ascii_lowercase();
            if low.ends_with(".esm") || low.ends_with(".esp") || low.ends_with(".esl") {
                out.plugins.push(name.to_string());
            }
        }
        if l.contains("LOD generation done") || l.to_ascii_lowercase().contains("completed successfully") {
            out.done = true;
        }
        if out.output.is_none()
            && let Some(o) = l.split("] Output: ").nth(1)
        {
            out.output = Some(o.trim().to_string());
        }
    }
    out
}

// ---------------------------------------------------------------------------- Synthesis

/// A time with its UTC offset (`2026-10-29 15:47:28.696 +03:00`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZonedStamp {
    pub local: LocalStamp,
    pub offset_minutes: i32,
}

impl ZonedStamp {
    /// Seconds since 1970 (UTC).
    pub fn unix(&self) -> i64 {
        unix_of(&self.local) - i64::from(self.offset_minutes) * 60
    }
}

/// Seconds since 1970 of a civil time taken as UTC (days from civil, Howard Hinnant).
pub fn unix_of(t: &LocalStamp) -> i64 {
    let (y, m, d) = (i64::from(t.year), i64::from(t.month), i64::from(t.day));
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second)
}

fn zoned(line: &str) -> Option<ZonedStamp> {
    // `2026-10-29 15:47:28.696 +03:00 [INF] …`
    let mut w = line.split_whitespace();
    let d: Vec<u32> = w.next()?.split('-').filter_map(|x| x.parse().ok()).collect();
    let t = w.next()?;
    let off = w.next()?;
    let t: Vec<u32> = t.split(['.', ':']).take(3).filter_map(|x| x.parse().ok()).collect();
    if d.len() != 3 || t.len() != 3 {
        return None;
    }
    let sign = if off.starts_with('-') { -1 } else { 1 };
    let (oh, om) = off.trim_start_matches(['+', '-']).split_once(':')?;
    let offset_minutes = sign * (oh.parse::<i32>().ok()? * 60 + om.parse::<i32>().ok()?);
    Some(ZonedStamp {
        local: LocalStamp { year: d[0] as i32, month: d[1], day: d[2], hour: t[0], minute: t[1], second: t[2] },
        offset_minutes,
    })
}

/// What one Synthesis log says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SynthLog {
    /// `Opening Synthesis v0.36.6` → `0.36.6`.
    pub version: Option<String>,
    pub started: Option<ZonedStamp>,
    pub ended: Option<ZonedStamp>,
    /// The enabled plugins of the run's first `Load Order:` block, in order.
    pub load_order: Vec<String>,
    /// «Files to export» entries (file names).
    pub files_to_export: Vec<String>,
    /// «Exported patch to final destination: <dir>».
    pub exported: Option<String>,
    pub finished_patches: usize,
    pub errors: usize,
}

/// Reads one Synthesis log.
pub fn parse_synthesis_log(text: &str) -> SynthLog {
    let mut out = SynthLog::default();
    let mut in_order = 0u8; // 0: not yet, 1: reading, 2: done
    let mut in_export = false;
    for l in text.lines() {
        let l = l.trim_end();
        let z = zoned(l);
        if out.started.is_none() {
            out.started = z;
        }
        if z.is_some() {
            out.ended = z;
        }
        // The message after `[INF] [T52] `.
        let msg = l.split("] [T").nth(1).and_then(|r| r.split_once("] ")).map(|(_, m)| m).unwrap_or("");
        if l.contains("[ERR]") || l.contains("[FTL]") {
            out.errors += 1;
        }
        if let Some(v) = msg.split("Opening Synthesis v").nth(1) {
            out.version = Some(v.trim_end_matches(['=', ' ']).trim().to_string());
        }
        if in_order == 1 {
            // ` [  0] [X] Skyrim.esm`
            let t = msg.trim_start();
            if let Some(r) = t.strip_prefix('[')
                && let Some((_, rest)) = r.split_once("] ")
            {
                if let Some(name) = rest.strip_prefix("[X] ") {
                    out.load_order.push(name.trim().to_string());
                }
                continue;
            }
            in_order = 2;
        }
        if in_order == 0 && msg.trim() == "Load Order:" {
            in_order = 1;
            continue;
        }
        if msg.trim() == "Files to export:" {
            in_export = true;
            continue;
        }
        if in_export {
            let t = msg.trim();
            if z.is_some() && !t.is_empty() && !t.contains(':') {
                out.files_to_export.push(t.rsplit(['\\', '/']).next().unwrap_or(t).to_string());
                continue;
            }
            in_export = false;
        }
        if let Some(d) = msg.split("Exported patch to final destination: ").nth(1) {
            out.exported = Some(d.trim().to_string());
        }
        if msg.trim() == "Finished patch." {
            out.finished_patches += 1;
        }
    }
    out
}

/// An enabled patcher of a Synthesis profile (`PipelineSettings.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynthPatcher {
    pub name: String,
    pub on: bool,
    /// `RemoteRepoPath` of a Git patcher, the path of a solution patcher.
    pub source: String,
    /// What decides the patcher's code: branch, tag or commit, and its versioning.
    pub version: String,
}

/// The patchers of the Skyrim SE profiles of `PipelineSettings.json` (`Profiles[].Groups[].Patchers[]`).
pub fn synthesis_patchers(text: &str) -> Vec<SynthPatcher> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in v["Profiles"].as_array().into_iter().flatten() {
        if !p["TargetRelease"].as_str().is_some_and(|r| r.eq_ignore_ascii_case("SkyrimSE")) {
            continue;
        }
        for g in p["Groups"].as_array().into_iter().flatten() {
            let group_on = g["On"].as_bool().unwrap_or(true);
            for pt in g["Patchers"].as_array().into_iter().flatten() {
                let name = pt["Nickname"].as_str().or_else(|| pt["Name"].as_str()).unwrap_or("?").to_string();
                let source = pt["RemoteRepoPath"]
                    .as_str()
                    .or_else(|| pt["SolutionPath"].as_str())
                    .or_else(|| pt["PathToExecutable"].as_str())
                    .unwrap_or("")
                    .to_string();
                let version = ["PatcherVersioning", "TargetTag", "TargetCommit", "TargetBranch", "LatestTag"]
                    .iter()
                    .map(|k| format!("{k}={}", pt[*k]))
                    .collect::<Vec<_>>()
                    .join(";");
                out.push(SynthPatcher { name, on: group_on && pt["On"].as_bool().unwrap_or(true), source, version });
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------ plugins

/// Record facts of a plugin for the LOD tools and Synthesis.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldFacts {
    /// Labels of its top groups (`ARMO`, `WEAP`, `WRLD`…).
    pub top: Vec<String>,
    /// It has a `WRLD` group.
    pub wrld: bool,
    /// Worldspace records (`WRLD`).
    pub worlds: u32,
    /// `REFR` / `ACHR` inside the `WRLD` group (exterior and persistent world cells).
    pub refr: u32,
    pub land: u32,
    pub cell: u32,
}

/// Largest `WRLD` group walked (bigger ones keep only `wrld = true`).
pub const MAX_WRLD_GROUP: u64 = 512 << 20;

/// Facts of a plugin file: the TES4 header, then every top group header (by seeking), and, with
/// `walk_world`, the `WRLD` group walked record by record (record contents are never read or
/// decompressed). Base masters need no walk: their worldspaces are in every LOD.
pub fn world_facts_file(path: &Path, walk_world: bool) -> std::io::Result<WorldFacts> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = [0u8; 24];
    f.read_exact(&mut head)?;
    if &head[0..4] != b"TES4" {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "не плагин TES4"));
    }
    let le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64;
    let mut pos = 24 + le(&head[4..8]);
    let mut out = WorldFacts::default();
    while pos + 24 <= len {
        f.seek(SeekFrom::Start(pos))?;
        let mut g = [0u8; 24];
        f.read_exact(&mut g)?;
        if &g[0..4] != b"GRUP" {
            break;
        }
        let size = le(&g[4..8]);
        if size < 24 {
            break;
        }
        let label = String::from_utf8_lossy(&g[8..12]).into_owned();
        if &g[8..12] == b"WRLD" {
            out.wrld = true;
        }
        if &g[8..12] == b"WRLD" && walk_world && size <= MAX_WRLD_GROUP {
            let body_len = (size - 24).min(len.saturating_sub(pos + 24));
            let mut body = vec![0u8; body_len as usize];
            f.read_exact(&mut body)?;
            count_world(&body, &mut out);
        }
        if !out.top.contains(&label) {
            out.top.push(label);
        }
        pos += size;
    }
    Ok(out)
}

/// Whether a plugin adds exterior world objects or landscape — what the LOD tools build from: a
/// `REFR` or `LAND` record inside its `WRLD` group (the exterior cells of its worldspaces).
/// Group and record headers only, by seeking, and it stops at the first hit, so a big worldspace
/// plugin costs a few reads (interior cells live in the `CELL` group and never count).
pub fn world_has_objects(path: &Path) -> std::io::Result<bool> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = [0u8; 24];
    f.read_exact(&mut head)?;
    if &head[0..4] != b"TES4" {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "не плагин TES4"));
    }
    let le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64;
    let mut pos = 24 + le(&head[4..8]);
    let mut wrld = None;
    while pos + 24 <= len {
        f.seek(SeekFrom::Start(pos))?;
        let mut g = [0u8; 24];
        f.read_exact(&mut g)?;
        let size = le(&g[4..8]);
        if &g[0..4] != b"GRUP" || size < 24 {
            break;
        }
        if &g[8..12] == b"WRLD" {
            wrld = Some((pos + 24, (pos + size).min(len)));
            break;
        }
        pos += size;
    }
    let Some(top) = wrld else { return Ok(false) };
    // Depth first through the nested groups (world children, blocks, sub-blocks, cell children).
    let mut stack = vec![top];
    while let Some((mut pos, end)) = stack.pop() {
        while pos + 24 <= end {
            f.seek(SeekFrom::Start(pos))?;
            let mut h = [0u8; 24];
            f.read_exact(&mut h)?;
            let size = le(&h[4..8]);
            if &h[0..4] == b"GRUP" {
                if size < 24 || pos + size > end {
                    break;
                }
                stack.push((pos + size, end));
                stack.push((pos + 24, pos + size));
                break;
            }
            if &h[0..4] == b"REFR" || &h[0..4] == b"LAND" {
                return Ok(true);
            }
            pos += 24 + size;
        }
    }
    Ok(false)
}

/// Counts records inside the contents of a group (recursively).
fn count_world(data: &[u8], out: &mut WorldFacts) {
    let le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let mut stack: Vec<(usize, usize)> = vec![(0, data.len())];
    while let Some((mut pos, end)) = stack.pop() {
        while pos + 24 <= end {
            let tag = &data[pos..pos + 4];
            let size = le(&data[pos + 4..pos + 8]);
            if tag == b"GRUP" {
                if size < 24 || pos + size > end {
                    break;
                }
                stack.push((pos + 24, pos + size));
                pos += size;
                continue;
            }
            match tag {
                b"WRLD" => out.worlds += 1,
                b"REFR" | b"ACHR" => out.refr += 1,
                b"LAND" => out.land += 1,
                b"CELL" => out.cell += 1,
                _ => {}
            }
            pos += 24 + size;
        }
    }
}

/// Record types that patchers of `Synthesis.esp` change, with Russian words for the texts.
pub fn record_type_ru(label: &str) -> Option<&'static str> {
    Some(match label {
        "ARMO" => "броня",
        "WEAP" => "оружие",
        "AMMO" => "боеприпасы",
        "LVLI" => "списки предметов",
        "COBJ" => "рецепты",
        "BOOK" => "книги",
        "SCRL" => "свитки",
        "ENCH" => "зачарования",
        "PERK" => "перки",
        "ACTI" => "активаторы",
        "NPC_" => "персонажи",
        "SPEL" => "заклинания",
        "ALCH" => "зелья",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_hash_sees_every_part_and_ignores_order() {
        let f = |p: &'static str, s: u64, t: u64, m: &'static str| UnitFile { folded: p, size: s, mtime: t, provider: m };
        let a = vec![f("a", 1, 2, "x"), f("b", 3, 4, "y")];
        let b = vec![f("b", 3, 4, "y"), f("a", 1, 2, "x")];
        assert_eq!(unit_hash(&a), unit_hash(&b));
        for changed in [
            vec![f("a", 9, 2, "x"), f("b", 3, 4, "y")],
            vec![f("a", 1, 9, "x"), f("b", 3, 4, "y")],
            vec![f("a", 1, 2, "z"), f("b", 3, 4, "y")],
            vec![f("a", 1, 2, "x")],
        ] {
            assert_ne!(unit_hash(&a), unit_hash(&changed));
        }
    }

    #[test]
    fn patch_folders_count_only_with_their_info_file() {
        assert_eq!(patch_path("nemesis_engine\\mod\\tkds\\info.ini"), Some((PatchEngine::Nemesis, "tkds", "info.ini")));
        assert_eq!(
            patch_path("pandora_engine\\mod\\pandora\\x\\y.txt"),
            Some((PatchEngine::Pandora, "pandora", "x\\y.txt"))
        );
        assert_eq!(patch_path("pandora_engine\\skyrim\\template\\a.hkx"), None);
        assert_eq!(patch_path("nemesis_engine\\mod\\code"), None);
        assert!(is_patch_info(PatchEngine::Nemesis, "info.ini") && !is_patch_info(PatchEngine::Nemesis, "info.xml"));
        assert!(is_patch_info(PatchEngine::Pandora, "info.xml") && !is_patch_info(PatchEngine::Pandora, "sub\\info.xml"));
        assert_eq!(
            info_ini_name("\u{feff}name=TK Dodge RE / Ultimate Combat\r\nauthor=Maxsu\r\nauto=\r\n").as_deref(),
            Some("TK Dodge RE / Ultimate Combat")
        );
        assert_eq!(info_ini_name("author=x\nname=\n"), None);
        assert_eq!(
            info_xml_name("<mod code=\"pandora\">\n\t<name>Pandora Base</name>\n\t<author>M</author>\n</mod>").as_deref(),
            Some("Pandora Base")
        );
        assert_eq!(info_xml_name("<mod><named>x</named></mod>"), None);
    }

    #[test]
    fn active_mods_are_read_and_appended_with_a_new_priority() {
        let t = "[\n  {\n    \"code\": \"fhuzaz\",\n    \"active\": false,\n    \"priority\": 1\n  },\n  {\n    \"code\": \"Block\",\n    \"active\": true,\n    \"priority\": 2\n  }\n]";
        let e = parse_active_mods(t).unwrap();
        assert_eq!(e[1], ActiveEntry { code: "block".into(), active: true, priority: 2 });
        assert!(!e[0].active);
        let n = append_active_mods(t, &["estrus".into(), "fhuzaz".into()]).unwrap();
        let e = parse_active_mods(&n).unwrap();
        assert_eq!(e.len(), 3, "a listed code (the owner's «off») is never added again");
        assert_eq!(e[2], ActiveEntry { code: "estrus".into(), active: true, priority: 3 });
        assert!(!e[0].active, "fhuzaz stays off");
        assert!(n.contains("\n  {\n    \"code\": \"fhuzaz\""), "2-space indentation: {n}");
        assert_eq!(append_active_mods(t, &["block".into()]), None, "nothing to add");
        assert_eq!(parse_active_mods("not json"), None);
    }

    #[test]
    fn engine_log_names_patches_and_lists() {
        let log = "INFO : Skyrim Patcher 4.4.0-beta\nWARN : FNIS Parser > X > FAILED\n\
                   INFO : Pandora Mod 2 : Maxsu Block Overhaul - v.1.0.0\n\
                   INFO : Pandora Mod 107 : Pandora Base - v.1.0.0\n\
                   INFO : FNIS Mod 1 : FNIS_FlufyFoxO_chaurusflyer_List\n\
                   INFO : FNIS Mod 2 : FNIS_ZaZAnimationPack_List\nFATAL : Export > boom\n";
        let e = parse_engine_log(log);
        assert_eq!(e.version.as_deref(), Some("4.4.0-beta"));
        assert_eq!(e.patches, ["Maxsu Block Overhaul", "Pandora Base"]);
        assert_eq!(e.fnis, ["fnis_flufyfoxo_chaurusflyer_list", "fnis_zazanimationpack_list"]);
        assert_eq!((e.warnings, e.fatal_count), (1, 1));
    }

    #[test]
    fn fnis_lists_pair_with_their_graph_as_pandora_does() {
        let files: HashSet<String> = [
            // Human: list + graph.
            "meshes\\actors\\character\\animations\\wvlwerewolf\\fnis_wvlwerewolf_list.txt",
            "meshes\\actors\\character\\behaviors\\fnis_wvlwerewolf_behavior.hkx",
            // Creature, graph named by the folder + creature.
            "meshes\\actors\\werewolfbeast\\animations\\wvlwerewolf\\fnis_wvlwerewolf_werewolfbeast_list.txt",
            "meshes\\actors\\werewolfbeast\\behaviors\\fnis_wvlwerewolf_werewolfbeast_behavior.hkx",
            // Creature with the shared graph FNIS_<c>_Behavior.hkx (identifier without «project»).
            "meshes\\actors\\canine\\animations\\babo\\fnis_babo_dog_list.txt",
            "meshes\\actors\\canine\\behaviors\\fnis_dog_behavior.hkx",
            // The wolf lives in «behaviors wolf».
            "meshes\\actors\\canine\\animations\\w\\fnis_w_wolf_list.txt",
            "meshes\\actors\\canine\\behaviors wolf\\fnis_w_wolf_behavior.hkx",
            // Rejected: no graph (OJailbang), a canine list whose graph sits in the wrong folder,
            // an OAR folder (no list at all, never seen here).
            "meshes\\actors\\character\\animations\\ojailbang\\fnis_ojailbang_list.txt",
            "meshes\\actors\\canine\\animations\\x\\fnis_x_canine_list.txt",
            "meshes\\actors\\canine\\behaviors wolf\\fnis_x_dog_behavior.hkx",
            // First person: creature rule with «_1stperson» or «firstperson».
            "meshes\\actors\\character\\_1stperson\\animations\\fp\\fnis_fp_firstperson_list.txt",
            "meshes\\actors\\character\\_1stperson\\behaviors\\fnis_fp_firstperson_behavior.hkx",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let lists: Vec<String> = files.iter().filter(|f| f.ends_with("_list.txt")).cloned().collect();
        let (pairs, rejected) = pair_fnis_lists(&lists, &|p| files.contains(p));
        let ids: Vec<String> = pairs.iter().map(FnisPair::id).collect();
        assert_eq!(
            ids,
            [
                "fnis:canine:babo:dog",
                "fnis:canine:w:wolf",
                "fnis:character/_1stperson:fp:firstperson",
                "fnis:character:wvlwerewolf:human",
                "fnis:werewolfbeast:wvlwerewolf:werewolfbeast"
            ]
        );
        let babo = pairs.iter().find(|p| p.folder == "babo").unwrap();
        assert_eq!(babo.graph, "meshes\\actors\\canine\\behaviors\\fnis_dog_behavior.hkx");
        assert_eq!(babo.creature.as_deref(), Some("dog"));
        assert_eq!(babo.log_name(), "fnis_babo_dog_list");
        assert_eq!(
            rejected,
            [
                "meshes\\actors\\canine\\animations\\x\\fnis_x_canine_list.txt",
                "meshes\\actors\\character\\animations\\ojailbang\\fnis_ojailbang_list.txt"
            ]
        );
    }

    #[test]
    fn one_folder_with_a_list_per_creature_gives_a_unit_per_list() {
        // The real canine layout: `<mod>_canine` has no graph (rejected), `_dog` and `_wolf` are
        // taken by the dog and the wolf project.
        let files: HashSet<String> = [
            "meshes\\actors\\canine\\animations\\babomotiondata\\fnis_babomotiondata_canine_list.txt",
            "meshes\\actors\\canine\\animations\\babomotiondata\\fnis_babomotiondata_dog_list.txt",
            "meshes\\actors\\canine\\animations\\babomotiondata\\fnis_babomotiondata_wolf_list.txt",
            "meshes\\actors\\canine\\behaviors\\fnis_babomotiondata_dog_behavior.hkx",
            "meshes\\actors\\canine\\behaviors wolf\\fnis_babomotiondata_wolf_behavior.hkx",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let lists: Vec<String> = files.iter().filter(|f| f.ends_with("_list.txt")).cloned().collect();
        let (pairs, rejected) = pair_fnis_lists(&lists, &|p| files.contains(p));
        let ids: Vec<String> = pairs.iter().map(FnisPair::id).collect();
        assert_eq!(ids, ["fnis:canine:babomotiondata:dog", "fnis:canine:babomotiondata:wolf"]);
        assert_eq!(pairs.iter().map(FnisPair::log_name).collect::<Vec<_>>(), ["fnis_babomotiondata_dog_list", "fnis_babomotiondata_wolf_list"]);
        assert_eq!(rejected, ["meshes\\actors\\canine\\animations\\babomotiondata\\fnis_babomotiondata_canine_list.txt"]);
    }

    #[test]
    fn fnis_list_facts_count_animations_and_aa() {
        let t = "Version V1.0\n' comment b x x.hkx\nb -Tn A A.hkx\nb -Tn,AVb B B.hkx\n\nAAprefix xpe\nAAset _1hmeqp 1\nAAset _2hmeqp 1\n";
        assert_eq!(fnis_list_facts(t), FnisFacts { animations: 2, aa_prefix: Some("xpe".into()), aa_sets: 2 });
    }

    #[test]
    fn foreign_previous_output_is_the_authors() {
        let inst = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT");
        assert!(previous_output_foreign(
            "D:\\SteamLibrary\\steamapps\\common\\TRUE AE V5 EXT\\mods\\Pandora_Output\\meshes\\a.hkx\r\n",
            inst
        ));
        assert!(!previous_output_foreign("d:\\trueae\\trueae_v54_ext\\mods\\Pandora_Output OSTIM\\a.hkx\r\n\r\n", inst));
        assert!(!previous_output_foreign("", inst));
    }

    #[test]
    fn osp_sets_name_their_outputs_and_data_folders() {
        let t = "\u{feff}<?xml version=\"1.0\"?>\n<SliderSetInfo version=\"1\">\n    <SliderSet name=\"Obi_ElvenAssassin_Arms_3BA\">\n        <DataFolder>Obi_ElvenAssassin_Arms_3BA</DataFolder>\n        <SourceFile>Obi_ElvenAssassin_Arms_3BA.nif</SourceFile>\n        <OutputPath>Meshes\\Obicnii\\ElvenAssassin</OutputPath>\n        <OutputFile GenWeights=\"true\" PreventMorphFile=\"false\">ElvenAssassin Arm</OutputFile>\n        <Shape target=\"x\">x</Shape>\n        <Shape target=\"Hands\" DataFolder=\"CBBE\">Hands</Shape>\n    </SliderSet>\n    <SliderSet name=\"B &amp; C\"><DataFolder>B</DataFolder><OutputPath GenWeights=\"false\">meshes/b/</OutputPath><OutputFile>boots</OutputFile></SliderSet>\n</SliderSetInfo>";
        let s = parse_osp(t);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "Obi_ElvenAssassin_Arms_3BA");
        assert_eq!(s[0].output().as_deref(), Some("meshes\\obicnii\\elvenassassin\\elvenassassin arm"));
        assert!(s[0].gen_weights);
        assert_eq!(s[0].data_folders, ["CBBE", "Obi_ElvenAssassin_Arms_3BA"]);
        assert_eq!(s[1].name, "B & C");
        assert_eq!(s[1].output().as_deref(), Some("meshes\\b\\boots"));
        assert!(!s[1].gen_weights);
    }

    #[test]
    fn build_selection_and_bodyslide_log_sessions() {
        let b = parse_build_selection(
            "<BuildSelection>\n<OutputChoice path=\"meshes\\actors\\character\\character assets\\femalebody\" choice=\"CBBE 3BBB Body Amazing\"/>\n<ZapChoice project=\"P\" zap=\"Z\" choice=\"false\"/>\n</BuildSelection>",
        );
        assert_eq!(b.outputs.get("meshes\\actors\\character\\character assets\\femalebody").map(String::as_str), Some("CBBE 3BBB Body Amazing"));
        assert_eq!(b.zaps, 1);
        let log = "[#Log Sun Nov  1 23:38:27 2026]\n[23:38:27][3]\tBodySlideApp.cpp(147): Initializing BodySlide...\n\
                   [23:38:30][3]\tBodySlideApp.cpp(3849): Started batch build with options: Custom Path = D:\\I\\mods\\Bodyslide Output - 6 Clothing Sets\\, Cleaning = False, TRI = True\n\
                   [23:38:30][3]\tBodySlideApp.cpp(4154): Processing 'Wine Duchess (black) - Corset' (28 of 44)...\n\
                   [23:38:30][3]\tBodySlideApp.cpp(4154): Processing 'A' (1 of 44)...\n\
                   [23:38:32][3]\tBodySlideApp.cpp(4723): All group build sets processed successfully!\n\
                   [#Log Sat Nov  7 18:01:10 2026]\n[18:01:10][3]\tBodySlideApp.cpp(147): Initializing BodySlide...\n\
                   [#Log Sat Nov  8 10:00:00 2026]\n[10:00:01][3]\tx: Processing 'S' (1 of 1)...\n[10:00:02][3]\tx: Failed to build 'S': no data\n";
        let s = parse_log_bs(log);
        assert_eq!(s.len(), 2, "a session without a build is left out");
        assert_eq!(s[0].custom_path.as_deref(), Some("D:\\I\\mods\\Bodyslide Output - 6 Clothing Sets\\"));
        assert_eq!(s[0].sets, ["Wine Duchess (black) - Corset", "A"]);
        assert!(s[0].success && s[0].kind == Some(BsBuildKind::Group));
        assert_eq!(s[0].started, Some(LocalStamp { year: 2026, month: 11, day: 1, hour: 23, minute: 38, second: 27 }));
        assert_eq!(s[0].build_at.map(|t| (t.day, t.hour, t.minute, t.second)), Some((1, 23, 38, 30)));
        assert!(!s[1].success);
        assert_eq!(s[1].failed, ["S"]);
    }

    #[test]
    fn bodyslide_command_lines_per_version() {
        let dir = Path::new(r"D:\I\dxmod\tool-output\bodyslide-1\");
        assert_eq!(
            bodyslide_args(5, &BsTarget::Group("DXMod Rebuild".into()), dir, "_ClothingSets6 Zeroed", true),
            "--groupbuild \"DXMod Rebuild\" --targetdir \"D:\\I\\dxmod\\tool-output\\bodyslide-1\" --preset \"_ClothingSets6 Zeroed\" --trimorphs"
        );
        assert_eq!(
            bodyslide_args(6, &BsTarget::Sets(vec!["A".into(), "B".into()]), dir, "P", false),
            "--build \"A,B\" --targetdir \"D:\\I\\dxmod\\tool-output\\bodyslide-1\" --preset \"P\" --quiet"
        );
        let xml = slider_group_xml("DXMod Rebuild", &["A & B".into(), "C".into()]);
        assert_eq!(parse_slider_groups(&xml), [("DXMod Rebuild".to_string(), vec!["A & B".to_string(), "C".to_string()])]);
        let presets = parse_slider_presets(
            "<SliderPresets>\n<Preset name=\"_ClothingSets6 Zeroed\" set=\"CBBE 3BBB Body Amazing\">\n<Group name=\"_ClothingSets6 Build\"/>\n<SetSlider name=\"x\" size=\"big\" value=\"0\"/>\n</Preset>\n</SliderPresets>",
        );
        assert_eq!(
            presets,
            [("_ClothingSets6 Zeroed".to_string(), Some("CBBE 3BBB Body Amazing".to_string()), vec!["_ClothingSets6 Build".to_string()])]
        );
    }

    #[test]
    fn parsers_checked_against_real_formats() {
        // ActiveMods.json with gaps and an owner's «off» entry: the new code gets max+1, BOM kept out.
        let t = "\u{feff}[\n  {\n    \"code\": \"fhuzaz\",\n    \"active\": false,\n    \"priority\": 1\n  },\n  {\n    \"code\": \"tkds\",\n    \"active\": true,\n    \"priority\": 90\n  },\n  {\n    \"code\": \"block\",\n    \"active\": true,\n    \"priority\": 2\n  }\n]";
        let n = append_active_mods(t, &["estrus".into(), "bakofu".into(), "ESTRUS".into()]).unwrap();
        let e = parse_active_mods(&n).unwrap();
        assert_eq!(e.iter().map(|x| (x.code.as_str(), x.active, x.priority)).collect::<Vec<_>>(), [
            ("fhuzaz", false, 1),
            ("tkds", true, 90),
            ("block", true, 2),
            ("estrus", true, 91),
            ("bakofu", true, 92)
        ]);
        assert!(!n.starts_with('\u{feff}'));
        // Log_BS.txt: the owner's real lines (5.8.2), the trailing `\` of the custom path kept as
        // written, a 6.1.0 session with a failure and no success line.
        let log = "[#Log Sat Nov  7 18:02:00 2026]\n\
                   [18:02:00][3]\tBodySlideApp.cpp(147): Initializing BodySlide...\n\
                   [18:02:02][3]\tBodySlideApp.cpp(3849): Started batch build with options: Custom Path = D:\\TrueAE\\TRUEAE_V54_EXT\\mods\\Bodyslide Output - Anatomica Male Body\\, Cleaning = False, TRI = True\n\
                   [18:02:02][3]\tBodySlideApp.cpp(4154): Processing 'Anatomica Male Body' (1 of 1)...\n\
                   [18:02:03][3]\tBodySlideApp.cpp(4723): All group build sets processed successfully!\n\
                   [18:02:03][3]\tBodySlideApp.cpp(5386): BodySlide closed.\n\
                   [#Log Mon Nov 17 09:05:01 2026]\n\
                   [09:05:02][3]\tBodySlideApp.cpp(4154): Processing 'Set, With Comma' (1 of 2)...\n\
                   [09:05:02][1]\tBodySlideApp.cpp(4200): Failed to build 'Set, With Comma': no data\n";
        let s = parse_log_bs(log);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].custom_path.as_deref(), Some("D:\\TrueAE\\TRUEAE_V54_EXT\\mods\\Bodyslide Output - Anatomica Male Body\\"));
        assert_eq!((s[0].sets.clone(), s[0].success, s[0].kind), (vec!["Anatomica Male Body".to_string()], true, Some(BsBuildKind::Group)));
        assert_eq!(s[0].build_at.map(|t| (t.month, t.day, t.hour, t.minute, t.second)), Some((11, 7, 18, 2, 2)));
        assert_eq!((s[1].success, s[1].failed.clone()), (false, vec!["Set, With Comma".to_string()]));
        // The command line: never a `\` before a closing quote (it would escape the quote in
        // Windows argv parsing), quotes in names dropped.
        for dir in [r"D:\I\dxmod\tool-output\bodyslide-1\", r"D:\I\dxmod\tool-output\bodyslide-1\\", r"D:\I\out"] {
            let a = bodyslide_args(5, &BsTarget::Group("Grp \"x\"".into()), Path::new(dir), "My \"P\"", true);
            assert!(!a.contains("\\\""), "{a}");
            assert!(a.contains("--groupbuild \"Grp x\"") && a.contains("--preset \"My P\""), "{a}");
            assert!(a.contains("--targetdir \"D:\\I\\"), "{a}");
        }
    }

    #[test]
    fn lod_log_reads_the_last_session() {
        let t = "SSELODGen 4.1.5g starting session 2026-09-01 10:00:00\n[00:01] Background Loader: loading \"Old.esp\"...\n\
                 SSELODGen 4.1.5g EXTREMELY EXPERIMENTAL Terrain LOD Beta x64 (4CCB118A) starting session 2026-09-11 14:33:34\n\n\
                 [00:01] Background Loader: loading \"Skyrim.esm\"...\n[00:04] Background Loader: loading \"SkyrimSE.exe\"...\n\
                 [00:04] Background Loader: loading \"Update.esm\"...\n[00:05] Output: D:\\S\\Data\\meshes\\terrain\\Tamriel\\\n[26:32] LOD generation done.\n";
        let l = parse_lod_log(t);
        assert_eq!(l.plugins, ["Skyrim.esm", "Update.esm"]);
        assert!(l.done);
        assert_eq!(l.started.map(|s| (s.year, s.month, s.day, s.hour)), Some((2026, 9, 11, 14)));
        assert_eq!(l.output.as_deref(), Some("D:\\S\\Data\\meshes\\terrain\\Tamriel\\"));
        assert!(l.tool_line.unwrap().contains("4.1.5g"));
    }

    #[test]
    fn synthesis_log_has_the_load_order_and_the_export() {
        let t = "2026-10-29 15:47:18.811 +03:00 [INF] [T2] ============== Opening Synthesis v0.36.6 ==============\n\
                 2026-10-29 15:47:28.696 +03:00 [INF] [T52] Raw Load Order from C:\\x\\Plugins.txt:\n\
                 2026-10-29 15:47:28.697 +03:00 [INF] [T52] Load Order:\n\
                 2026-10-29 15:47:28.697 +03:00 [INF] [T52]  [  0] [X] Skyrim.esm\n\
                 2026-10-29 15:47:28.697 +03:00 [INF] [T52]  [  1] [ ] Off.esp\n\
                 2026-10-29 15:47:28.722 +03:00 [INF] [T52]  [3521] [X] Synthesis.esp\n\
                 2026-10-29 15:47:28.722 +03:00 [INF] [T52]  [3522] [X] After.esp\n\
                 2026-10-29 15:47:28.772 +03:00 [INF] [T13] Creating seed mod\n\
                 2026-10-29 15:47:28.774 +03:00 [INF] [T11] Load Order:\n\
                 2026-10-29 15:47:28.774 +03:00 [INF] [T11]  [  0] [X] Skyrim.esm\n\
                 2026-10-29 15:47:35.077 +03:00 [INF] [T52] Finished patch.\n\
                 2026-10-29 15:48:48.545 +03:00 [INF] [T12] Files to export:\n\
                 2026-10-29 15:48:48.545 +03:00 [INF] [T12]   Synthesis.esp\n\
                 2026-10-29 15:48:48.546 +03:00 [INF] [T12]   strings\\Synthesis_russian.strings\n\
                 2026-10-29 15:48:48.578 +03:00 [INF] [T12] Exported patch to final destination: D:\\S\\Data\n";
        let s = parse_synthesis_log(t);
        assert_eq!(s.version.as_deref(), Some("0.36.6"));
        assert_eq!(s.load_order, ["Skyrim.esm", "Synthesis.esp", "After.esp"]);
        assert_eq!(s.files_to_export, ["Synthesis.esp", "Synthesis_russian.strings"]);
        assert_eq!(s.exported.as_deref(), Some("D:\\S\\Data"));
        assert_eq!(s.finished_patches, 1);
        let st = s.started.unwrap();
        assert_eq!(st.offset_minutes, 180);
        assert_eq!(st.unix(), unix_of(&LocalStamp { year: 2026, month: 10, day: 29, hour: 12, minute: 47, second: 18 }));
        assert_eq!(unix_of(&LocalStamp { year: 1970, month: 1, day: 2, hour: 0, minute: 0, second: 0 }), 86_400);
    }

    #[test]
    fn synthesis_patchers_with_their_versions() {
        let t = r#"{"Profiles":[{"TargetRelease":"SkyrimSE","Groups":[{"On":true,"Patchers":[
            {"Nickname":"ArmorStat","On":true,"RemoteRepoPath":"https://github.com/x/ArmorStat","PatcherVersioning":"Branch","TargetBranch":"main"},
            {"Nickname":"Off","On":false,"RemoteRepoPath":"r"}]},
            {"On":false,"Patchers":[{"Nickname":"InOffGroup","On":true}]}]},
            {"TargetRelease":"Fallout4","Groups":[{"Patchers":[{"Nickname":"F4"}]}]}]}"#;
        let p = synthesis_patchers(t);
        let names: Vec<(&str, bool)> = p.iter().map(|x| (x.name.as_str(), x.on)).collect();
        assert_eq!(names, [("ArmorStat", true), ("Off", false), ("InOffGroup", false)]);
        assert!(p[0].version.contains("TargetBranch=\"main\""));
    }

    #[test]
    fn world_facts_count_records_inside_the_wrld_group() {
        fn rec(t: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut v = t.to_vec();
            v.extend((data.len() as u32).to_le_bytes());
            v.extend([0u8; 16]);
            v.extend(data);
            v
        }
        fn grup(label: &[u8; 4], kind: u32, body: &[u8]) -> Vec<u8> {
            let mut v = b"GRUP".to_vec();
            v.extend(((body.len() + 24) as u32).to_le_bytes());
            v.extend(label);
            v.extend(kind.to_le_bytes());
            v.extend([0u8; 8]);
            v.extend(body);
            v
        }
        let mut cell_children = grup(&[0; 4], 9, &[rec(b"REFR", b"r1"), rec(b"REFR", b"r2"), rec(b"LAND", b"l"), rec(b"ACHR", b"a")].concat());
        cell_children = [rec(b"CELL", b"c"), cell_children].concat();
        let world = grup(b"WRLD", 0, &[rec(b"WRLD", b"w"), grup(&[0; 4], 1, &grup(&[0; 4], 4, &cell_children))].concat());
        let file = [rec(b"TES4", b"hdr"), grup(b"ARMO", 0, &rec(b"ARMO", b"x")), world].concat();
        let p = std::env::temp_dir().join(format!("dxmod-regen-wrld-{}.esp", std::process::id()));
        std::fs::write(&p, &file).unwrap();
        assert!(world_has_objects(&p).unwrap(), "a REFR in an exterior cell");
        // Only a WRLD record and an empty cell, or only interior cells: no world objects.
        let bare = grup(b"WRLD", 0, &[rec(b"WRLD", b"w"), grup(&[0; 4], 1, &grup(&[0; 4], 4, &rec(b"CELL", b"c")))].concat());
        let interior = grup(b"CELL", 0, &grup(&[0; 4], 2, &[rec(b"CELL", b"c"), grup(&[0; 4], 9, &rec(b"REFR", b"r"))].concat()));
        let q = p.with_extension("bare.esp");
        std::fs::write(&q, [rec(b"TES4", b"hdr"), interior, bare].concat()).unwrap();
        assert!(!world_has_objects(&q).unwrap());
        // Landscape alone counts.
        let land = grup(b"WRLD", 0, &grup(&[0; 4], 1, &[rec(b"CELL", b"c"), grup(&[0; 4], 9, &rec(b"LAND", b"l"))].concat()));
        std::fs::write(&q, [rec(b"TES4", b"hdr"), land].concat()).unwrap();
        assert!(world_has_objects(&q).unwrap());
        let _ = std::fs::remove_file(&q);
        let w = world_facts_file(&p, true).unwrap();
        assert_eq!(world_facts_file(&p, false).unwrap().refr, 0);
        assert_eq!(w.top, ["ARMO", "WRLD"]);
        assert!(w.wrld);
        assert_eq!((w.worlds, w.refr, w.land, w.cell), (1, 3, 1, 1));
        std::fs::write(&p, b"nope").unwrap();
        assert!(world_facts_file(&p, true).is_err());
        let _ = std::fs::remove_file(&p);
        assert_eq!(record_type_ru("ARMO"), Some("броня"));
    }
}
