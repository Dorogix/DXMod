//! The tool registry (`data\tools.json`, embedded at build time): exe names, how to read the
//! version, the arguments that point a tool at the build's game, its output, download source
//! and requirements. The facts and their source URLs live in the data file.

use serde::Deserialize;

const EMBEDDED: &str = include_str!("../../../../data/tools.json");

/// `data\tools.json`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    pub schema: u32,
    #[serde(default)]
    pub checked: String,
    pub tools: Vec<ToolSpec>,
}

/// One tool.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    /// `ToolId` of the contract.
    pub id: String,
    pub name: String,
    /// Russian one-liner.
    pub purpose: String,
    /// Title of a DXMod-only entry (also the profile `custom_overwrites` key then).
    pub default_title: String,
    /// Exe file names, preferred first.
    pub exe: Vec<String>,
    /// Folders inside a mod where the exe may live (`CalienteTools\BodySlide`).
    #[serde(default)]
    pub mod_subdirs: Vec<String>,
    /// An MO2 executable with one of these arguments is this tool (QuickAutoClean on SSEEdit64).
    #[serde(default)]
    pub with_args: Vec<String>,
    /// An MO2 executable with one of these arguments is another tool.
    #[serde(default)]
    pub not_args: Vec<String>,
    /// Use another tool's exe with extra arguments when no exe of its own is found.
    #[serde(default)]
    pub fallback: Option<Fallback>,
    /// Version sources in order: `folder`, `pe`, `meta`, `log`.
    pub version: Vec<String>,
    #[serde(default)]
    pub log_files: Vec<String>,
    #[serde(default)]
    pub game_arg: Option<GameArg>,
    #[serde(default)]
    pub data_arg: Option<PathArg>,
    #[serde(default)]
    pub game_root_arg: Option<PathArg>,
    #[serde(default)]
    pub output_arg: Option<PathArg>,
    /// `vfs`: new files go through the VFS into the output mod (MO2 `custom_overwrites`);
    /// `folder`: the tool writes into `{out}` and DXMod copies the result into the output mod.
    pub output_kind: String,
    /// Tool settings DXMod reads (`bodyslide`, `pandora`, `synthesis`).
    #[serde(default)]
    pub config: Option<String>,
    /// A generator with its own output folder setting (BodySlide `OutputDataPath`, Pandora
    /// `outputPath`): that setting always points at the output mod's REAL folder, or at the real
    /// overwrite folder without one (never the virtual Data), so a file it rewrites is never
    /// rewritten inside another mod. The output mod comes from the profile (MO2's per-profile
    /// `custom_overwrites`) first: the setting itself is shared by every profile.
    #[serde(default)]
    pub real_output: bool,
    /// The output mod is left out of the VFS for this tool's runs (still enabled in the profile),
    /// so the tool never reads its own previous output from the virtual Data.
    #[serde(default)]
    pub hide_output_mod: bool,
    /// Switches of an unattended run (start the work, close when done), space-separated;
    /// `a|b`: aliases, the first is added when none of them is in the arguments already (a
    /// switch given twice would make Pandora's parser drop every switch). `None`: none.
    #[serde(default)]
    pub unattended_args: Option<String>,
    /// User data inside a tool installed as a mod, kept when the mod is updated (exact paths
    /// relative to the mod folder).
    #[serde(default)]
    pub user_data: Option<UserData>,
    #[serde(default)]
    pub suggested_output: Option<String>,
    /// Folded name parts of existing output mods (to suggest one of the build's mods).
    #[serde(default)]
    pub output_match: Vec<String>,
    pub download: Download,
    #[serde(default)]
    pub requires: Vec<Require>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub facts: Vec<String>,
    #[serde(default)]
    pub unverified: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserData {
    /// Settings files at these exact relative paths.
    pub files: Vec<String>,
    /// Folders whose files are the user's (presets): relative paths.
    pub folders: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fallback {
    pub tool: String,
    pub add_args: String,
}

/// The game mode switch, added when the exe name does not select the game already.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameArg {
    pub arg: String,
    #[serde(default)]
    pub unless_exe_contains: Option<String>,
}

/// A path switch: kept when the user's arguments have one (`prefix`), else `format` is added.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathArg {
    pub prefix: String,
    #[serde(default)]
    pub also_prefix: Vec<String>,
    pub format: String,
}

impl PathArg {
    /// Every prefix of the switch (case-insensitive).
    pub fn prefixes(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.prefix.as_str()).chain(self.also_prefix.iter().map(String::as_str))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    /// `nexus` | `github` | `other`.
    pub site: String,
    pub url: String,
    #[serde(default)]
    pub nexus_mod_id: Option<i64>,
    #[serde(default)]
    pub github_repo: Option<String>,
    #[serde(default)]
    pub tag_prefix: Option<String>,
    #[serde(default)]
    pub assets: Vec<AssetRule>,
    /// `tool` | `mod`.
    pub install_as: String,
    /// Folder name under `<instance>\tools` (`tool` installs).
    #[serde(default)]
    pub folder: Option<String>,
    /// Glob of the Nexus file name or title.
    #[serde(default)]
    pub file_glob: Option<String>,
    /// Comes with another tool's download (one archive).
    #[serde(default)]
    pub same_as: Option<String>,
}

/// A release asset, chosen in order; `needs`: only when that .NET runtime is installed.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetRule {
    pub glob: String,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub needs: Option<RuntimeNeed>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeNeed {
    pub framework: String,
    pub major: u32,
}

/// A requirement: `mod` (by Nexus id or name), `dotnetSdk`, `dotnetRuntime`, `vcredist`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Require {
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub nexus_mod_id: Option<i64>,
    #[serde(default)]
    pub r#match: Vec<String>,
    #[serde(default)]
    pub min: Option<u32>,
    #[serde(default)]
    pub framework: Option<String>,
    #[serde(default)]
    pub major: Option<u32>,
}

/// Every `ToolId` of the contract, in the order of the Tools screen.
pub const TOOL_IDS: [&str; 9] = [
    "xedit",
    "xedit-autoclean",
    "bodyslide",
    "outfitstudio",
    "pandora",
    "texgen",
    "dyndolod",
    "xlodgen",
    "synthesis",
];

impl Registry {
    /// Parses a registry text.
    pub fn parse(text: &str) -> Result<Registry, String> {
        let r: Registry = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("data\\tools.json: {e}"))?;
        r.validate()?;
        Ok(r)
    }

    /// The registry built into DXMod.
    pub fn embedded() -> &'static Registry {
        static R: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
        R.get_or_init(|| Registry::parse(EMBEDDED).expect("embedded data\\tools.json is valid"))
    }

    pub fn get(&self, id: &str) -> Option<&ToolSpec> {
        self.tools.iter().find(|t| t.id == id)
    }

    fn validate(&self) -> Result<(), String> {
        if self.schema != 1 {
            return Err(format!("data\\tools.json: unknown schema {}", self.schema));
        }
        for id in TOOL_IDS {
            if self.get(id).is_none() {
                return Err(format!("data\\tools.json: no tool «{id}»"));
            }
        }
        for t in &self.tools {
            let bad = |what: &str| Err(format!("data\\tools.json: {}: {what}", t.id));
            if !TOOL_IDS.contains(&t.id.as_str()) {
                return bad("unknown id");
            }
            if t.exe.is_empty() || t.version.is_empty() {
                return bad("no exe or version source");
            }
            if let Some(v) = t
                .version
                .iter()
                .find(|v| !matches!(v.as_str(), "folder" | "pe" | "meta" | "log"))
            {
                return bad(&format!("version source {v}"));
            }
            if !matches!(t.output_kind.as_str(), "vfs" | "folder") {
                return bad("outputKind");
            }
            if t.output_kind == "folder" && t.output_arg.is_none() {
                return bad("outputKind folder needs outputArg");
            }
            if !matches!(t.download.site.as_str(), "nexus" | "github" | "other")
                || !matches!(t.download.install_as.as_str(), "tool" | "mod")
            {
                return bad("download site / installAs");
            }
            if t.download.site == "github" && t.download.github_repo.is_none() {
                return bad("github download without githubRepo");
            }
            if t.download.site == "nexus" && t.download.nexus_mod_id.is_none() {
                return bad("nexus download without nexusModId");
            }
            if t.download.install_as == "tool" && t.download.folder.is_none() {
                return bad("tool install without folder");
            }
            for r in &t.requires {
                let ok = match r.kind.as_str() {
                    "mod" => r.nexus_mod_id.is_some() || !r.r#match.is_empty(),
                    "dotnetSdk" => r.min.is_some(),
                    "dotnetRuntime" => r.framework.is_some() && r.major.is_some(),
                    "vcredist" => true,
                    _ => false,
                };
                if !ok {
                    return bad(&format!("requirement {}", r.name));
                }
            }
            if t.sources.is_empty() {
                return bad("no sources");
            }
        }
        Ok(())
    }
}

/// Case-insensitive glob with `*` (any run) and `?` (one character).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_registry_parses_and_names_every_tool() {
        let r = Registry::embedded();
        assert_eq!(r.tools.len(), TOOL_IDS.len());
        let x = r.get("xedit").unwrap();
        assert_eq!(x.exe[0], "SSEEdit64.exe");
        assert_eq!(x.data_arg.as_ref().unwrap().format, "-D:\"{data}\\\"");
        assert_eq!(x.download.github_repo.as_deref(), Some("TES5Edit/TES5Edit"));
        let d = r.get("dyndolod").unwrap();
        assert_eq!(d.output_kind, "folder");
        let mods: Vec<i64> = d.requires.iter().filter_map(|q| q.nexus_mod_id).collect();
        assert_eq!(mods, [52897, 97720]);
        assert_eq!(d.download.nexus_mod_id, Some(68518));
        let p = r.get("pandora").unwrap();
        assert_eq!(p.game_root_arg.as_ref().unwrap().format, "--tesv:\"{game}\"");
        assert!(p.data_arg.is_none(), "Pandora has no data switch");
        let s = r.get("synthesis").unwrap();
        assert_eq!(s.requires[0].kind, "dotnetSdk");
        assert_eq!(s.requires[0].min, Some(5));
        for t in &r.tools {
            assert!(t.sources.iter().all(|u| !u.trim().is_empty()), "{}", t.id);
        }
    }

    #[test]
    fn bad_registries_are_refused() {
        let ok = EMBEDDED;
        assert!(Registry::parse(ok).is_ok());
        let no_sources = ok.replacen("\"sources\": [\n        \"https://github.com/TES5Edit/TES5Edit/releases/latest\",", "\"sources\": [], \"x\": [", 1);
        assert!(Registry::parse(&no_sources).is_err());
        let bad_kind = ok.replacen("\"outputKind\": \"vfs\"", "\"outputKind\": \"disk\"", 1);
        assert!(Registry::parse(&bad_kind).unwrap_err().contains("outputKind"));
        assert!(Registry::parse("{}").is_err());
    }

    #[test]
    fn globs() {
        assert!(glob_match("xEdit.*.7z", "xEdit.4.1.5f.7z"));
        assert!(glob_match("*EXPERIMENTAL*", "xEdit.4.1.5c.EXTREMELY.EXPERIMENTAL.7z"));
        assert!(glob_match(
            "Pandora_Behaviour_Engine_v*_win-x64_net.zip",
            "Pandora_Behaviour_Engine_v5.0.0-beta_win-x64_net.zip"
        ));
        assert!(!glob_match(
            "Pandora_Behaviour_Engine_v*_win-x64_net.zip",
            "Pandora_Behaviour_Engine_v5.0.0-beta_win-x86_net.zip"
        ));
        assert!(glob_match("synthesis.zip", "Synthesis.zip"));
        assert!(!glob_match("a?c", "abbc"));
        assert!(glob_match("*", ""));
    }
}
