//! Tool arguments: the user's MO2 arguments are kept as they are; DXMod only appends the
//! switches that point the tool at the build (game mode, Data or game folder, output folder)
//! when the user's arguments do not have them already.

use std::path::{Path, PathBuf};

use doryx_core::text::fold_case;

use super::registry::{PathArg, ToolSpec};

/// The paths that fill the placeholders of the registry formats.
#[derive(Debug, Clone)]
pub struct ArgPaths {
    /// `{data}`: the game Data folder (no trailing separator).
    pub data: PathBuf,
    /// `{game}`: the game folder.
    pub game: PathBuf,
    /// `{out}`: DXMod's output folder of a `folder` tool.
    pub out: Option<PathBuf>,
}

/// The effective arguments and what they say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuiltArgs {
    pub args: String,
    /// Russian notes on switches of the user that point elsewhere (kept as they are).
    pub warnings: Vec<String>,
    /// The output folder in the user's arguments (they set their own `-o:`).
    pub user_output: Option<PathBuf>,
}

/// Splits an argument string like a Windows command line, keeping quotes inside the tokens
/// (`-D:"C:\a b\"` is one token).
pub fn tokens(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in args.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A token without its quotes.
fn unquoted(token: &str) -> String {
    token.replace('"', "")
}

/// Whether the token is the switch `prefix` (`-D:`, `--tesv`): the prefix itself, followed by
/// a value (`-D:x`, `--tesv:x`, `--tesv=x`) — never a longer switch name.
fn is_switch(token: &str, prefix: &str) -> bool {
    let t = fold_case(&unquoted(token)).into_owned();
    let p = fold_case(prefix).into_owned();
    if !t.starts_with(&p) {
        return false;
    }
    let rest = &t[p.len()..];
    p.ends_with(':') || rest.is_empty() || rest.starts_with([':', '='])
}

/// The path value of a switch: the rest of the token, or the next token (`--tesv "x"`).
fn switch_value(tokens: &[String], i: usize, prefix: &str) -> Option<PathBuf> {
    let t = unquoted(&tokens[i]);
    let rest = t.get(prefix.len()..)?.trim_start_matches([':', '=']);
    let raw = if rest.is_empty() {
        tokens.get(i + 1).map(|n| unquoted(n))?
    } else {
        rest.to_string()
    };
    let raw = raw.trim().trim_end_matches(['\\', '/']);
    (!raw.is_empty()).then(|| PathBuf::from(raw))
}

/// The value of the first switch with one of `prefixes` in `args`.
pub fn find_switch(args: &str, prefixes: &[&str]) -> Option<(String, Option<PathBuf>)> {
    let toks = tokens(args);
    toks.iter().enumerate().find_map(|(i, t)| {
        prefixes
            .iter()
            .find(|p| is_switch(t, p))
            .map(|p| (p.to_string(), switch_value(&toks, i, p)))
    })
}

/// Whether the argument string has the plain switch `name` (`-sse`, `"-sse"`, `-qac`).
pub fn has_flag(args: &str, name: &str) -> bool {
    tokens(args)
        .iter()
        .any(|t| fold_case(&unquoted(t)) == fold_case(name))
}

/// Same folder, compared case-insensitively without trailing separators.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| {
        fold_case(&p.to_string_lossy().replace('/', "\\"))
            .trim_end_matches('\\')
            .to_string()
    };
    n(a) == n(b)
}

/// Game mode switches of xEdit-based tools (xeInit.pas `GameModes`).
const GAME_MODES: [&str; 13] = [
    "-tes5vr", "-fo4vr", "-tes3", "-tes4", "-tes5", "-enderalse", "-enderal", "-sse", "-fo3",
    "-fnv", "-fo4", "-fo76", "-sf1",
];

fn fill(format: &str, p: &ArgPaths) -> String {
    let path = |x: &Path| x.display().to_string().trim_end_matches('\\').to_string();
    format
        .replace("{data}", &path(&p.data))
        .replace("{game}", &path(&p.game))
        .replace("{out}", &p.out.as_deref().map(path).unwrap_or_default())
}

/// Appends `arg` with a space.
fn push(out: &mut String, arg: &str) {
    if !out.trim().is_empty() {
        if !out.ends_with(' ') {
            out.push(' ');
        }
    } else {
        out.clear();
    }
    out.push_str(arg);
}

/// Checks / adds one path switch. `expected`: the folder it should name (`None`: any).
fn path_switch(
    out: &mut String,
    user: &str,
    spec: &PathArg,
    paths: &ArgPaths,
    expected: Option<&Path>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Option<PathBuf> {
    let prefixes: Vec<&str> = spec.prefixes().collect();
    match find_switch(user, &prefixes) {
        Some((prefix, value)) => {
            if let (Some(want), Some(have)) = (expected, value.as_deref())
                && !same_path(want, have)
            {
                warnings.push(format!(
                    "В аргументах указано {prefix}{} — это не {what} сборки ({}). DXMod оставил \
                     ваш аргумент как есть.",
                    have.display(),
                    want.display()
                ));
            }
            value
        }
        None => {
            push(out, &fill(&spec.format, paths));
            None
        }
    }
}

/// The arguments DXMod passes: `user` (the MO2 entry's, or `extra` from the registry fallback)
/// plus the missing switches of `spec` for `exe`.
pub fn build(spec: &ToolSpec, exe: &Path, user: &str, paths: &ArgPaths) -> BuiltArgs {
    let mut out = user.trim().to_string();
    let mut warnings = Vec::new();
    let exe_name = fold_case(
        &exe.file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
    .into_owned();
    if let Some(g) = &spec.game_arg {
        let named = g
            .unless_exe_contains
            .as_deref()
            .is_some_and(|w| exe_name.contains(&fold_case(w).into_owned()));
        let given = GAME_MODES.iter().any(|m| has_flag(user, m));
        if !named && !given {
            push(&mut out, &g.arg);
        }
    }
    if let Some(d) = &spec.data_arg {
        path_switch(&mut out, user, d, paths, Some(&paths.data), "папка Data", &mut warnings);
    }
    if let Some(r) = &spec.game_root_arg {
        // Pandora accepts the game folder or its Data folder.
        let prefixes: Vec<&str> = r.prefixes().collect();
        match find_switch(user, &prefixes) {
            Some((prefix, Some(have)))
                if !same_path(&have, &paths.game) && !same_path(&have, &paths.data) =>
            {
                warnings.push(format!(
                    "В аргументах указано {prefix} {} — это не папка игры сборки ({}). DXMod \
                     оставил ваш аргумент как есть.",
                    have.display(),
                    paths.game.display()
                ));
            }
            Some(_) => {}
            None => push(&mut out, &fill(&r.format, paths)),
        }
    }
    let mut user_output = None;
    if let Some(o) = &spec.output_arg {
        if paths.out.is_some() {
            user_output = path_switch(&mut out, user, o, paths, None, "", &mut warnings);
        } else if let Some((_, v)) = find_switch(user, &o.prefixes().collect::<Vec<_>>()) {
            user_output = v;
        }
    }
    BuiltArgs {
        args: out,
        warnings,
        user_output,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::registry::Registry;

    fn paths() -> ArgPaths {
        ArgPaths {
            data: PathBuf::from(r"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data"),
            game: PathBuf::from(r"D:\TrueAE\TRUEAE_V54_EXT\Stock Game"),
            out: Some(PathBuf::from(r"D:\TrueAE\TRUEAE_V54_EXT\dxmod\tool-output\dyndolod")),
        }
    }

    fn spec(id: &str) -> ToolSpec {
        Registry::embedded().get(id).unwrap().clone()
    }

    #[test]
    fn xedit_gets_the_stock_game_data_folder() {
        let p = paths();
        let b = build(&spec("xedit"), Path::new(r"D:\I\tools\SSEEdit 4.1.5f\SSEEdit64.exe"), "", &p);
        assert_eq!(b.args, r#"-D:"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data\""#);
        assert!(b.warnings.is_empty());
        // xEdit64.exe does not name the game: -sse first.
        let b = build(&spec("xedit"), Path::new(r"D:\x\xEdit64.exe"), "", &p);
        assert_eq!(b.args, r#"-sse -D:"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data\""#);
    }

    #[test]
    fn the_users_arguments_are_kept() {
        let p = paths();
        let exe = Path::new(r"D:\I\tools\SSEEdit 4.1.5f\SSEEdit64.exe");
        let b = build(&spec("xedit"), exe, "-IKnowWhatImDoing -l:ru", &p);
        assert_eq!(
            b.args,
            r#"-IKnowWhatImDoing -l:ru -D:"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data\""#
        );
        // Their own -D: stays, and a wrong one is reported, never replaced.
        let b = build(&spec("xedit"), exe, r#"-d:"E:\Steam\Skyrim Special Edition\Data\" -cache"#, &p);
        assert_eq!(b.args, r#"-d:"E:\Steam\Skyrim Special Edition\Data\" -cache"#);
        assert_eq!(b.warnings.len(), 1, "{:?}", b.warnings);
        assert!(b.warnings[0].contains(r"E:\Steam"), "{:?}", b.warnings);
        let b = build(
            &spec("xedit"),
            exe,
            r#"-D:"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data""#,
            &p,
        );
        assert!(b.warnings.is_empty(), "same folder without the trailing backslash");
        // -D:... is not mistaken for -Data or other switches.
        assert!(!is_switch("-DontCache", "-D:"));
        assert!(is_switch("-D:x", "-d:"));
    }

    #[test]
    fn lod_tools_get_game_mode_data_and_output() {
        let p = paths();
        let b = build(&spec("dyndolod"), Path::new(r"D:\I\tools\DynDOLOD\DynDOLODx64.exe"), "", &p);
        assert_eq!(
            b.args,
            r#"-sse -d:"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data\" -o:"D:\TrueAE\TRUEAE_V54_EXT\dxmod\tool-output\dyndolod\""#
        );
        assert_eq!(b.user_output, None);
        // xLODGen from MO2 with its quoted "-sse" and an own output folder.
        let b = build(
            &spec("xlodgen"),
            Path::new(r"D:\I\tools\xLODGen\SSELODGenx64.exe"),
            r#""-sse" -o:"D:\LOD Out\""#,
            &p,
        );
        assert_eq!(
            b.args,
            r#""-sse" -o:"D:\LOD Out\" -d:"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data\""#
        );
        assert_eq!(b.user_output, Some(PathBuf::from(r"D:\LOD Out")));
        // SSELODGenx64.exe names the game itself.
        let b = build(&spec("xlodgen"), Path::new(r"D:\x\SSELODGenx64.exe"), "", &p);
        assert!(!b.args.contains("-sse"), "{}", b.args);
    }

    #[test]
    fn pandora_gets_the_game_folder_without_a_trailing_backslash() {
        let p = paths();
        let exe = Path::new(r"D:\I\mods\Pandora\Pandora Behaviour Engine+.exe");
        let b = build(&spec("pandora"), exe, "", &p);
        assert_eq!(b.args, r#"--tesv:"D:\TrueAE\TRUEAE_V54_EXT\Stock Game""#);
        let b = build(&spec("pandora"), exe, r#"--auto_run --tesv "D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data""#, &p);
        assert_eq!(b.args, r#"--auto_run --tesv "D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data""#);
        assert!(b.warnings.is_empty(), "the Data folder is accepted too");
        let b = build(&spec("pandora"), exe, r#"-tesv:"E:\Steam\Skyrim""#, &p);
        assert_eq!(b.warnings.len(), 1);
    }

    #[test]
    fn tools_without_switches_keep_exactly_the_users_arguments() {
        let p = paths();
        let b = build(&spec("synthesis"), Path::new(r"D:\I\tools\Synthesis\Synthesis.exe"), " -p Main ", &p);
        assert_eq!(b.args, "-p Main");
        let b = build(&spec("bodyslide"), Path::new(r"D:\m\BodySlide x64.exe"), "", &p);
        assert_eq!(b.args, "");
    }

    #[test]
    fn tokens_keep_quoted_spaces() {
        assert_eq!(
            tokens(r#" -a  -D:"C:\a b\" "x y" z"#),
            [r"-a", r#"-D:"C:\a b\""#, r#""x y""#, "z"]
        );
        assert!(has_flag(r#""-sse""#, "-SSE"));
        assert!(!has_flag("-ssex", "-sse"));
    }
}
