//! Pandora Behaviour Engine+ before and after a run (facts from the 4.4.0-beta source, see
//! `data\tools.json` and `target-work` notes):
//!
//! - `<output>\Pandora_Engine\PreviousOutput.txt` lists ABSOLUTE paths that Pandora deletes
//!   before it exports (`BasePackFileExporter.LoadMetaData`). Paths inside the virtual Data would
//!   delete files of OTHER mods through the VFS, so before a run whose output is the output mod's
//!   real folder they are moved to the same relative path under that folder; any other path is
//!   dropped (Pandora skips missing files, so nothing is lost but a deletion outside its output).
//! - `<output>\Pandora_Engine\ActiveMods.json` is the user's patch selection; with a new output
//!   folder it is copied there from the virtual Data so the selection is kept.
//! - what Pandora may write: `meshes\<path inside Pandora_Engine\Skyrim\Template>` (`PackFile.cs`),
//!   the two animation data files and the FNIS AA config.
//! - `Engine.log` (in the output folder) has `Pandora Mod N : …` lines only after a successful
//!   run (`SkyrimPatcher.GetPostRunMessages`); `FATAL : …` lines are export or engine failures.

use std::path::Path;

use doryx_core::text::fold_case;

pub const ENGINE_DIR: &str = "Pandora_Engine";
pub const PREVIOUS_OUTPUT: &str = "PreviousOutput.txt";
pub const ACTIVE_MODS: &str = "ActiveMods.json";
pub const ENGINE_LOG: &str = "Engine.log";

/// When `line` is a path inside the folder `dir` (any case, `\` or `/`): the rest after the
/// separator, in its original case with `\` separators. A rest that could leave the folder or
/// name another drive is never "inside": a leading separator, a `:`, or a component that is empty
/// or only dots and spaces once Win32 trims its trailing dots and spaces (`.`, `..`, `...`, `.. `):
/// `<Data>\..\..\X` or `<out>\..\Horsepower\x` are refused.
fn under(line: &str, dir: &Path) -> Option<String> {
    let d = dir.display().to_string();
    let d = d.trim_end_matches(['\\', '/']);
    let norm = |c: char| if c == '/' { '\\' } else { c };
    let mut it = line.char_indices();
    for dc in d.chars() {
        let (_, lc) = it.next()?;
        if !norm(dc).to_lowercase().eq(norm(lc).to_lowercase()) {
            return None;
        }
    }
    let (i, sep) = it.next()?;
    if !matches!(sep, '\\' | '/') {
        return None;
    }
    let rest = line[i + sep.len_utf8()..].replace('/', "\\");
    let safe = !rest.contains(':')
        && rest
            .split('\\')
            .all(|c| !c.trim_end_matches([' ', '.']).is_empty());
    safe.then_some(rest)
}

/// What [`rewrite_previous_output`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PreviousRewrite {
    /// The new file (`None`: nothing to change).
    pub text: Option<String>,
    /// Lines moved from the virtual Data to the real output folder.
    pub moved: usize,
    /// Lines dropped (outside both folders, or empty).
    pub dropped: Vec<String>,
    /// Every listed path relative to Data / the output folder (the files Pandora wrote last time).
    pub rels: Vec<String>,
}

/// `PreviousOutput.txt` for a run whose output is the real folder `out` (`data`: the virtual
/// Data Pandora reads). Lines are written like .NET's `StreamWriter.WriteLine` (CRLF, no BOM).
pub fn rewrite_previous_output(text: &str, data: &Path, out: &Path) -> PreviousRewrite {
    let mut r = PreviousRewrite::default();
    let mut lines = Vec::new();
    let out_s = out.display().to_string();
    let out_s = out_s.trim_end_matches('\\');
    for raw in text.trim_start_matches('\u{feff}').split('\n') {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            // A blank line would make Pandora throw (`new FileInfo("")`): never kept.
            if !line.is_empty() {
                r.dropped.push(line.to_string());
            }
            continue;
        }
        if let Some(rel) = under(line, out) {
            lines.push(format!("{out_s}\\{rel}"));
            r.rels.push(rel);
        } else if let Some(rel) = under(line, data) {
            lines.push(format!("{out_s}\\{rel}"));
            r.rels.push(rel);
            r.moved += 1;
        } else {
            r.dropped.push(line.to_string());
        }
    }
    let mut t = lines.join("\r\n");
    if !t.is_empty() {
        t.push_str("\r\n");
    }
    // Anything else than exactly this text (a blank line in the middle, another line end, a
    // dropped or moved line) is written again.
    if t != text {
        r.text = Some(t);
    }
    r
}

/// The switches of Pandora's command line that set its output folder (`CommandLineParser.cs`:
/// `--output` / `-o`, any case, value after `:`, `=`, joined, or as the next argument), matched the
/// way Pandora matches them (`PreprocessArguments`: the longest alias the token starts with). Every
/// one whose folder is not `keep` is removed (with its value); returns the new arguments and the
/// removed switches. 4.4.0-beta parses the switch but does not use it; a later version may.
pub fn strip_output_switch(args: &str, keep: &Path) -> (String, Vec<String>) {
    // Pandora's aliases, longest first (`OrderByDescending(alias => alias.Length)`).
    const ALIASES: [&str; 9] =
        ["--skyrim_debug64", "--auto_close", "--auto_run", "--output", "--tesv", "-tesv", "-ar", "-ac", "-o"];
    let toks = super::args::tokens(args);
    let mut kept: Vec<&str> = Vec::new();
    let mut removed = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        let plain = t.replace('"', "");
        let low = plain.to_ascii_lowercase();
        let alias = if low.starts_with('-') { ALIASES.iter().find(|a| low.starts_with(*a)) } else { None };
        if let Some(a) = alias.filter(|a| matches!(**a, "--output" | "-o")) {
            let rest = &plain[a.len()..];
            // The value: the rest of the token, else the next one unless that is a switch itself
            // (a lone `-o` never takes `--auto_run` or `--tesv:…` with it).
            let next = toks.get(i + 1).map(|n| n.replace('"', "")).filter(|n| !n.trim_start().starts_with('-'));
            let (value, taken) = if rest.is_empty() {
                match next {
                    Some(n) => (n, 2),
                    None => (String::new(), 1),
                }
            } else {
                (rest.strip_prefix([':', '=']).unwrap_or(rest).to_string(), 1)
            };
            let end = (i + taken).min(toks.len());
            let v = value.trim().trim_end_matches(['\\', '/']);
            if !v.is_empty() && super::args::same_path(Path::new(v), keep) {
                kept.extend(toks[i..end].iter().map(String::as_str));
            } else {
                removed.push(toks[i..end].join(" "));
            }
            i = end;
            continue;
        }
        kept.push(t);
        i += 1;
    }
    if removed.is_empty() {
        return (args.to_string(), removed);
    }
    (kept.join(" "), removed)
}

/// Whether Pandora's `PreviousOutput.txt` in `out` was written at `since` or later and lists at
/// least one file (`SaveMetaData` lists only the files it exported successfully).
pub fn previous_output_written(out: &Path, since: std::time::SystemTime) -> bool {
    let p = out.join(ENGINE_DIR).join(PREVIOUS_OUTPUT);
    let fresh = std::fs::metadata(&p).and_then(|m| m.modified()).is_ok_and(|t| t >= since);
    fresh && std::fs::read_to_string(&p).is_ok_and(|t| t.lines().any(|l| !l.trim().is_empty()))
}

/// Pandora's own files in its output folder, which say nothing about a build: its log, the patch
/// selection and the previous-output list.
pub fn is_bookkeeping(rel: &str) -> bool {
    let r = fold_case(&rel.replace('/', "\\")).into_owned();
    r == "engine.log" || r == r"pandora_engine\activemods.json" || r == r"pandora_engine\previousoutput.txt"
}

/// Files Pandora may write, relative to Data: `meshes\<path inside the template>` of every
/// `.hkx` in `<exe dir>\Pandora_Engine\Skyrim\Template`, the animation data files and the FNIS
/// AA config.
pub fn output_candidates(exe_dir: &Path) -> Vec<String> {
    let template = exe_dir.join(ENGINE_DIR).join("Skyrim").join("Template");
    let mut out = vec![
        r"meshes\animationdatasinglefile.txt".to_string(),
        r"meshes\animationsetdatasinglefile.txt".to_string(),
        r"SKSE\Plugins\fnis_aa\config.json".to_string(),
    ];
    let mut stack = vec![(template, String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}\\{name}") };
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push((e.path(), rel)),
                Ok(t) if t.is_file() && fold_case(&name).ends_with(".hkx") => out.push(format!("meshes\\{rel}")),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// Active entries of an `ActiveMods.json` (`[{"code", "active", "priority"}]`); `None` when it
/// cannot be read.
pub fn active_mods(text: &str) -> Option<usize> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    Some(v.as_array()?.iter().filter(|e| e["active"].as_bool() == Some(true)).count())
}

/// What `Engine.log` of an unattended run says: `Ok(n)` with the patches it reports as built,
/// or why the run cannot count as done. `active`: active entries of `ActiveMods.json` before
/// the run (`None`: unknown).
pub fn engine_log_verdict(log: &str, active: Option<usize>) -> Result<usize, String> {
    if let Some(f) = log.lines().find(|l| l.starts_with("FATAL")) {
        let f: String = f.chars().take(240).collect();
        return Err(format!("в Engine.log есть критическая ошибка: «{}»", f.trim()));
    }
    let built = log.lines().filter(|l| l.starts_with("INFO : Pandora Mod ")).count();
    if built == 0 && active.unwrap_or(0) > 0 {
        return Err(
            "в Engine.log нет списка собранных патчей (строк «Pandora Mod …»): сборка не закончилась \
             успешно или началась раньше, чем Pandora прочитала список патчей"
                .to_string(),
        );
    }
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn previous_output_moves_from_the_virtual_data_to_the_real_output() {
        let data = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\Data");
        let out = Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\mods\Pandora_Output OSTIM");
        let text = "D:\\TrueAE\\TRUEAE_V54_EXT\\Stock Game\\Data\\meshes\\actors\\character\\Behaviors\\0_Master.hkx\r\n\
                    d:\\trueae\\TRUEAE_V54_EXT\\stock game\\data\\meshes\\actors\\horse\\Characters\\Horse.hkx\r\n\
                    D:\\TrueAE\\TRUEAE_V54_EXT\\mods\\Pandora_Output OSTIM\\meshes\\actors\\giant\\Behaviors\\GiantBehavior.hkx\r\n\
                    D:\\TrueAE\\TRUEAE_V54_EXT\\mods\\Pandora_Output\\meshes\\old.hkx\r\n\
                    D:\\TrueAE\\TRUEAE_V54_EXT\\Stock Game\\DataX\\meshes\\a.hkx\r\n\
                    D:\\TrueAE\\TRUEAE_V54_EXT\\Stock Game\\Data\r\n\
                    \r\n   \r\n";
        let r = rewrite_previous_output(text, data, out);
        assert_eq!(r.moved, 2);
        assert_eq!(
            r.text.as_deref(),
            Some(
                "D:\\TrueAE\\TRUEAE_V54_EXT\\mods\\Pandora_Output OSTIM\\meshes\\actors\\character\\Behaviors\\0_Master.hkx\r\n\
                 D:\\TrueAE\\TRUEAE_V54_EXT\\mods\\Pandora_Output OSTIM\\meshes\\actors\\horse\\Characters\\Horse.hkx\r\n\
                 D:\\TrueAE\\TRUEAE_V54_EXT\\mods\\Pandora_Output OSTIM\\meshes\\actors\\giant\\Behaviors\\GiantBehavior.hkx\r\n"
            )
        );
        assert_eq!(
            r.rels,
            [
                r"meshes\actors\character\Behaviors\0_Master.hkx",
                r"meshes\actors\horse\Characters\Horse.hkx",
                r"meshes\actors\giant\Behaviors\GiantBehavior.hkx"
            ]
        );
        assert_eq!(r.dropped.len(), 4, "another mod, a look-alike folder, Data itself, a blank line: {:?}", r.dropped);
        // Already right: nothing to write.
        let again = rewrite_previous_output(r.text.as_deref().unwrap(), data, out);
        assert_eq!((again.text, again.moved, again.rels.len()), (None, 0, 3));
        assert_eq!(rewrite_previous_output("", data, out).text, None);
        // Cyrillic folders fold like the paths DXMod builds.
        let ru = Path::new(r"D:\Игры\Сборка\Stock Game\Data");
        let r = rewrite_previous_output("D:\\ИГРЫ\\сборка\\Stock Game\\Data\\meshes\\a.hkx\n", ru, Path::new(r"D:\Игры\Сборка\mods\Вывод"));
        assert_eq!(r.text.as_deref(), Some("D:\\Игры\\Сборка\\mods\\Вывод\\meshes\\a.hkx\r\n"));
    }

    #[test]
    fn candidates_come_from_the_template_and_engine_log_is_read_honestly() {
        let base = std::env::temp_dir().join(format!("dxmod-pandora-cand-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let t = base.join(r"Pandora_Engine\Skyrim\Template");
        for f in [r"actors\horse\behaviors\horsebehavior.hkx", r"actors\horse\horseproject.hkx", "vanilla_projectpaths.txt"] {
            let p = t.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let c = output_candidates(&base);
        assert!(c.contains(&r"meshes\actors\horse\behaviors\horsebehavior.hkx".to_string()), "{c:?}");
        assert!(c.contains(&r"meshes\actors\horse\horseproject.hkx".to_string()));
        assert!(c.contains(&r"meshes\animationdatasinglefile.txt".to_string()));
        assert!(!c.iter().any(|x| x.ends_with("vanilla_projectpaths.txt")));
        assert_eq!(output_candidates(&PathBuf::from(r"C:\no\such")).len(), 3);
        let _ = std::fs::remove_dir_all(&base);

        assert_eq!(active_mods(r#"[{"code":"a","active":true,"priority":1},{"code":"b","active":false,"priority":2}]"#), Some(1));
        assert_eq!(active_mods("not json"), None);
        let ok = "INFO : Skyrim Patcher 4.4.0-beta\nINFO : Pandora Mod 2 : Maxsu Block Overhaul - v.1.0.0\nINFO : Pandora Mod 3 : X - v.1\n";
        assert_eq!(engine_log_verdict(ok, Some(2)), Ok(2));
        let empty = "INFO : Skyrim Patcher 4.4.0-beta\nWARN : something\n";
        assert!(engine_log_verdict(empty, Some(5)).unwrap_err().contains("нет списка собранных патчей"));
        assert_eq!(engine_log_verdict(empty, Some(0)), Ok(0), "nothing active: nothing to list");
        let fatal = format!("{ok}FATAL : Export > defaultmale~0_master > FAILED > boom\n");
        assert!(engine_log_verdict(&fatal, Some(2)).unwrap_err().contains("FATAL : Export > defaultmale~0_master"));
    }

    #[test]
    fn blank_lines_and_escaping_paths_never_stay_in_the_list() {
        let data = Path::new(r"D:\I\Stock Game\Data");
        let out = Path::new(r"D:\I\mods\Out");
        // Already in the output, but a blank line in the middle (Pandora would throw on it).
        let text = "D:\\I\\mods\\Out\\meshes\\a.hkx\r\n\r\nD:\\I\\mods\\Out\\meshes\\b.hkx\r\n";
        let r = rewrite_previous_output(text, data, out);
        assert_eq!(r.text.as_deref(), Some("D:\\I\\mods\\Out\\meshes\\a.hkx\r\nD:\\I\\mods\\Out\\meshes\\b.hkx\r\n"));
        assert_eq!((r.moved, r.rels.len()), (0, 2));
        // LF line ends are written again as Pandora writes them; nothing else changes.
        let lf = rewrite_previous_output("D:\\I\\mods\\Out\\meshes\\a.hkx\n", data, out);
        assert_eq!(lf.text.as_deref(), Some("D:\\I\\mods\\Out\\meshes\\a.hkx\r\n"));
        // `..`, `.`, empty components, a drive or stream colon, a leading separator: dropped,
        // never moved or kept (they would point outside the folder).
        let bad = [
            "D:\\I\\Stock Game\\Data\\..\\..\\X.hkx",
            "D:\\I\\mods\\Out\\..\\Horsepower\\meshes\\h.hkx",
            "D:\\I\\Stock Game\\Data\\meshes\\.\\a.hkx",
            "D:\\I\\Stock Game\\Data\\\\meshes\\a.hkx",
            "D:\\I\\Stock Game\\Data\\C:\\x.hkx",
            "D:\\I\\mods\\Out\\meshes\\a.hkx:stream",
            "D:\\I\\Stock Game\\Data/../x.hkx",
            // Win32 trims trailing dots and spaces: these are `..` or empty too.
            "D:\\I\\Stock Game\\Data\\...\\x.hkx",
            "D:\\I\\Stock Game\\Data\\.. \\..\\x.hkx",
            "D:\\I\\mods\\Out\\. .\\x.hkx",
            "D:\\I\\mods\\Out\\meshes\\ \\x.hkx",
        ];
        let r = rewrite_previous_output(&bad.join("\r\n"), data, out);
        assert_eq!(r.text.as_deref(), Some(""), "{:?}", r);
        assert_eq!((r.moved, r.dropped.len(), r.rels.len()), (0, bad.len(), 0));
        // Forward slashes are made backslashes.
        let r = rewrite_previous_output("D:/I/Stock Game/Data/meshes/a.hkx\r\n", data, out);
        assert_eq!(r.text.as_deref(), Some("D:\\I\\mods\\Out\\meshes\\a.hkx\r\n"));
        assert_eq!(r.rels, ["meshes\\a.hkx"]);
    }

    #[test]
    fn output_switches_are_found_in_every_form_pandora_accepts() {
        let out = Path::new(r"D:\I\mods\Pandora_Output OSTIM");
        let elsewhere = r"D:\I\Stock Game\Data";
        let tesv = "--tesv:\"D:\\I\\Stock Game\"";
        for (args, removed) in [
            (format!("--output \"{elsewhere}\" {tesv}"), format!("--output \"{elsewhere}\"")),
            (format!("--OUTPUT:\"{elsewhere}\" {tesv}"), format!("--OUTPUT:\"{elsewhere}\"")),
            (format!("--output=\"{elsewhere}\" {tesv}"), format!("--output=\"{elsewhere}\"")),
            (format!("--output\"{elsewhere}\" {tesv}"), format!("--output\"{elsewhere}\"")),
            (format!("-o \"{elsewhere}\" {tesv}"), format!("-o \"{elsewhere}\"")),
            (format!("-O:{} {tesv}", r"D:\Other"), r"-O:D:\Other".to_string()),
            (format!("-o={} {tesv}", r"D:\Other"), r"-o=D:\Other".to_string()),
            (format!("-o{} {tesv}", r"D:\Other"), r"-oD:\Other".to_string()),
            // Pandora reads any token starting with -o as -o (the rest is its value).
            (format!("-other {tesv}"), "-other".to_string()),
        ] {
            let (new, gone) = strip_output_switch(&args, out);
            assert_eq!(gone, [removed], "{args}");
            assert_eq!(new, tesv, "{args}");
        }
        // A switch without a value goes too, alone: the switch after it is never its value.
        let (new, gone) = strip_output_switch(&format!("{tesv} -o"), out);
        assert_eq!((new.as_str(), gone), (tesv, vec!["-o".to_string()]));
        let (new, gone) = strip_output_switch(&format!("-o --auto_run {tesv} --output \"-x\""), out);
        assert_eq!(gone, ["-o", "--output"]);
        assert_eq!(new, format!("--auto_run {tesv} \"-x\""));
        // The real output folder itself, other switches: kept as they are.
        let same = format!("-o \"{}\\\" --auto_run -ac {tesv}", out.display());
        assert_eq!(strip_output_switch(&same, out), (same.clone(), Vec::<String>::new()));
        let plain = format!("{tesv}  -ar --skyrim_debug64");
        assert_eq!(strip_output_switch(&plain, out), (plain.clone(), Vec::<String>::new()));
        // Two of them: both go.
        let (new, gone) = strip_output_switch(&format!("-o:\"{elsewhere}\" -ar --output x {tesv}"), out);
        assert_eq!(gone.len(), 2);
        assert_eq!(new, format!("-ar {tesv}"));
    }

    #[test]
    fn bookkeeping_files_and_a_fresh_list() {
        assert!(is_bookkeeping("Engine.log") && is_bookkeeping(r"pandora_engine\PreviousOutput.txt"));
        assert!(is_bookkeeping("Pandora_Engine/ActiveMods.json"));
        assert!(!is_bookkeeping(r"meshes\actors\character\behaviors\0_master.hkx"));
        let base = std::env::temp_dir().join(format!("dxmod-pandora-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let list = base.join(r"Pandora_Engine\PreviousOutput.txt");
        std::fs::create_dir_all(list.parent().unwrap()).unwrap();
        std::fs::write(&list, "D:\\x\\meshes\\a.hkx\r\n").unwrap();
        let before = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        assert!(previous_output_written(&base, before));
        assert!(!previous_output_written(&base, std::time::SystemTime::now() + std::time::Duration::from_secs(60)), "old");
        std::fs::write(&list, "\r\n  \r\n").unwrap();
        assert!(!previous_output_written(&base, before), "empty");
        assert!(!previous_output_written(&base.join("none"), before), "missing");
        let _ = std::fs::remove_dir_all(&base);
    }
}
