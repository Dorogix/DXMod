//! `doryx-probe`: reports what a (hooked) process sees in the file system.
//!
//! Read-only unless `--create` or `--pandora-sim` is given: it lists folders, opens and reads
//! files, and writes its report to `--out <file>` (which must lie outside the virtual tree) and to
//! stdout.
//!
//! Commands, processed in order:
//! `--out <file>` `--limit <n>` `--list <dir>` `--stat <file>` `--read <file>`
//! `--create <file> <text>` `--cwd` `--env <NAME>` `--sleep <ms>` `--exit <code>`
//! `--exit-from <file>` (the exit code written in that file, when it exists)
//! `--pandora-sim <files joined by |>` (Pandora's own folders, see `pandora_sim`), preceded by
//! `--pandora-log <text with \n>` or `--pandora-log-file <file>` (when it exists) for another
//! `Engine.log` than a successful build's, and `--pandora-files-file <file>` (when it exists) for
//! other files than the ones `--pandora-sim` names
//! `--spawn <exe> <args separated by spaces>` (starts a child and goes on, like a loader)
//! `--spawn-sep <sep> <exe> <args separated by sep>` (the same, for a child that spawns again)
//! `--crash-if <crash log folder> <signature> <files joined by |>`: a fake game for the crash
//! hunter. When every file (as the process sees it, e.g. `<game>\Data\SKSE\Plugins\X.dll`) is
//! visible, it writes a Crash Logger style `crash-<unix ms>.log` with that signature
//! (`Module.dll+0001234`) into the folder and exits with `0xC0000005` after the report;
//! otherwise it goes on and the final `--exit` decides.
//! `--crash-spec <file>`: the same, read from a file (for paths with spaces): the log folder, the
//! signature, then the files, one per line; `write|<file>|<text>` lines are written first (what a
//! game writes while it runs). A missing spec file means no crash.
//! `--papyrus-sim <file>`: a fake game's Papyrus log for «Пульс Papyrus», one command per line:
//! `dir|<Logs\Script>`, `rotate` (0→1→2→3 and a new `Papyrus.0.log`, kept open while the «game»
//! runs, as the game does), `line|<text>` (with the game's timestamp, local time), `raw|<text>`
//! (no timestamp, `\t` = tab), `burst|<n>|<text>` (`{k}` = the line number), `sleep|<ms>`,
//! `copy|<from>|<to>` (a new file, as a save written now). Each write is flushed at once.
//! `--groupbuild <group>` / `--build <sets,…>` with `--targetdir <dir>` `--preset <name>`
//! `--trimorphs` `--quiet`: a fake BodySlide build (see `bodyslide_sim`), after every other switch.

use std::fs;
use std::io::Read;
use std::path::PathBuf;

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

/// `--crash-if`: when every file is visible, writes a Crash Logger style log with `sig` into
/// `dir`; returns whether the «game» crashed.
fn crash_if(dir: &std::path::Path, sig: &str, files: &[String], lines: &mut Vec<String>) -> bool {
    let all = files
        .iter()
        .map(|f| f.trim())
        .filter(|f| !f.is_empty())
        .all(|f| fs::metadata(f).is_ok());
    lines.push(format!("CRASH_IF\t{sig}\t{all}"));
    if !all {
        return false;
    }
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let (module, offset) = sig.split_once('+').unwrap_or((sig, "0000000"));
    let log = format!(
        "Skyrim SSE v1.6.1170\nCrashLoggerSSE v1-27-0-0 doryx-probe\n\n\
         Unhandled exception \"EXCEPTION_ACCESS_VIOLATION\" at 0x7FF600001234 \
         {module}+{offset}\tmov rcx, [rcx+0x130]\n\
         Access Violation: Tried to read memory at 0x000000000130\n\n\
         CALL STACK ([P]robable / [S]tack scan):\n\
         \t[ 0][P] 0x7FF600001234 {module}+{offset}\n\n\
         PLUGINS:\n\t[ 0]     Skyrim.esm\n"
    );
    let _ = fs::create_dir_all(dir);
    match fs::write(dir.join(format!("crash-{ms}.log")), log) {
        Ok(()) => lines.push(format!("CRASHED\t{sig}")),
        Err(e) => lines.push(format!("CRASH_LOG_ERR\t{e}")),
    }
    true
}

/// The string value of `"key": "…"` in a small JSON file (JSON escapes `\\` and `\"` undone).
fn json_str(text: &str, key: &str) -> Option<String> {
    let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = text[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut v = String::new();
    let mut it = rest.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => return Some(v),
            '\\' => v.push(it.next()?),
            c => v.push(c),
        }
    }
    None
}

/// `--pandora-sim <files relative to Data, joined by |>`: what Pandora Behaviour Engine+
/// 4.4.0-beta does with its folders (its source: `PathSettings.cs`, `OutputPaths.cs`,
/// `BasePackFileExporter.cs`, `PackFileExporter.cs`). Reads `Settings.json` next to the exe
/// (`gameDataPath`; `outputPath` when that folder exists, else the Data folder), reads
/// `<out>\Pandora_Engine\ActiveMods.json`, deletes every existing file listed in
/// `<out>\Pandora_Engine\PreviousOutput.txt`, then for each file: reports whether it is visible
/// in Data, deletes `<out>\<file>` when it exists and creates it again, lists the written files
/// in PreviousOutput.txt and writes `<out>\Engine.log` (`log`).
fn pandora_sim(files: &str, log: &str, lines: &mut Vec<String>) {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default();
    let settings = fs::read_to_string(exe_dir.join("Settings.json")).unwrap_or_default();
    let data = PathBuf::from(json_str(&settings, "gameDataPath").unwrap_or_default());
    let out = json_str(&settings, "outputPath")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| data.clone());
    lines.push(format!("PSIM_DATA\t{}", data.display()));
    lines.push(format!("PSIM_OUT\t{}", out.display()));
    let engine = out.join("Pandora_Engine");
    match fs::read_to_string(engine.join("ActiveMods.json")) {
        Ok(t) => lines.push(format!("PSIM_ACTIVE\t{}", esc(&t))),
        Err(_) => lines.push("PSIM_ACTIVE\tMISSING".into()),
    }
    if let Ok(prev) = fs::read_to_string(engine.join("PreviousOutput.txt")) {
        for l in prev.lines().filter(|l| !l.trim().is_empty()) {
            if fs::metadata(l).is_ok() {
                match fs::remove_file(l) {
                    Ok(()) => lines.push(format!("PSIM_DELETED\t{l}")),
                    Err(e) => lines.push(format!("PSIM_DELETE_ERR\t{l}\t{e}")),
                }
            }
        }
    }
    let mut written = Vec::new();
    for rel in files.split('|').filter(|r| !r.is_empty()) {
        let seen = fs::metadata(data.join(rel)).is_ok();
        lines.push(format!("PSIM_SEES\t{rel}\t{seen}"));
        let p = out.join(rel);
        if let Some(d) = p.parent() {
            let _ = fs::create_dir_all(d);
        }
        if p.exists() {
            let _ = fs::remove_file(&p);
        }
        match fs::write(&p, format!("pandora-sim {rel}")) {
            Ok(()) => {
                lines.push(format!("PSIM_WROTE\t{}", p.display()));
                written.push(p.display().to_string());
            }
            Err(e) => lines.push(format!("PSIM_WRITE_ERR\t{}\t{e}", p.display())),
        }
    }
    let _ = fs::create_dir_all(&engine);
    let list: String = written.iter().map(|w| format!("{w}\r\n")).collect();
    let _ = fs::write(engine.join("PreviousOutput.txt"), list);
    let _ = fs::write(out.join("Engine.log"), log.replace("\\n", "\r\n"));
}

/// What a fake BodySlide is asked to build (`--groupbuild` / `--build`, `--targetdir`, `--preset`,
/// `--trimorphs`, `--quiet`; the switches of BodySlide 5.8.2 / 6.1.0, `BodySlideApp.h`).
#[derive(Default)]
struct BsSim {
    group: Option<String>,
    sets: Option<String>,
    target: Option<String>,
    preset: Option<String>,
    quiet: bool,
}

/// The text of `<tag ...>text</tag>` after `from`.
fn tag_text(s: &str, tag: &str) -> Option<String> {
    let i = s.find(&format!("<{tag}"))?;
    let rest = &s[i..];
    let gt = rest.find('>')?;
    let body = &rest[gt + 1..];
    let end = body.find(&format!("</{tag}>"))?;
    Some(body[..end].trim().replace("&amp;", "&"))
}

/// A fake BodySlide build, as BodySlide does it: reads `Config.xml` next to the exe for the game's
/// Data folder, the group (5.8.2) from `<Data>\CalienteTools\BodySlide\SliderGroups\*.xml` and the
/// projects from `…\SliderSets\*.osp` (both through the VFS), writes each set's
/// `<target>\<OutputPath>\<OutputFile>{_0,_1}.nif` (or `.nif` without GenWeights) and appends a
/// session to `Log_BS.txt` next to the exe. A set it cannot find is a `Failed to build` line and no
/// success line.
fn bodyslide_sim(b: &BsSim, lines: &mut Vec<String>) {
    use std::io::Write;
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default();
    let config = fs::read_to_string(exe_dir.join("Config.xml")).unwrap_or_default();
    let data = PathBuf::from(tag_text(&config, "GameDataPath").unwrap_or_default());
    let bs = data.join("CalienteTools").join("BodySlide");
    let members: Vec<String> = match (&b.group, &b.sets) {
        (_, Some(s)) => s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        (Some(g), None) => {
            let mut v = Vec::new();
            for e in fs::read_dir(bs.join("SliderGroups")).into_iter().flatten().flatten() {
                let t = fs::read_to_string(e.path()).unwrap_or_default();
                if let Some(i) = t.find(&format!("<Group name=\"{g}\"")) {
                    let body = t[i..].split("</Group>").next().unwrap_or("");
                    for m in body.split("<Member name=\"").skip(1) {
                        v.push(m.split('"').next().unwrap_or("").replace("&amp;", "&"));
                    }
                }
            }
            v
        }
        _ => Vec::new(),
    };
    lines.push(format!("BS_MEMBERS\t{}", members.join("|")));
    // Every slider set the virtual Data shows: name -> (path, file, gen weights).
    let mut known: Vec<(String, String, String, bool)> = Vec::new();
    for e in fs::read_dir(bs.join("SliderSets")).into_iter().flatten().flatten() {
        let t = fs::read_to_string(e.path()).unwrap_or_default();
        for s in t.split("<SliderSet name=\"").skip(1) {
            let name = s.split('"').next().unwrap_or("").replace("&amp;", "&");
            let path = tag_text(s, "OutputPath").unwrap_or_default();
            let file = tag_text(s, "OutputFile").unwrap_or_default();
            known.push((name, path, file, s.contains("GenWeights=\"true\"")));
        }
    }
    let target = PathBuf::from(b.target.clone().unwrap_or_default());
    let head = asctime_now();
    let clock = head.split_whitespace().nth(3).unwrap_or("00:00:00").to_string();
    let mut log = format!("[#Log {head}]\n");
    log.push_str(&format!("[{clock}][3]\tBodySlideApp.cpp(147): Initializing BodySlide...\n"));
    let mut failed = 0;
    for (i, m) in members.iter().enumerate() {
        log.push_str(&format!("[{clock}][3]\tBodySlideApp.cpp(4154): Processing '{m}' ({} of {})...\n", i + 1, members.len()));
        let Some((_, path, file, gw)) = known.iter().find(|k| k.0 == *m) else {
            log.push_str(&format!("[{clock}][1]\tBodySlideApp.cpp(4200): Failed to build '{m}': no such set\n"));
            failed += 1;
            continue;
        };
        let dir = target.join(path.replace('/', "\\").trim_matches('\\'));
        let _ = fs::create_dir_all(&dir);
        let files: Vec<String> = if *gw { vec![format!("{file}_0.nif"), format!("{file}_1.nif")] } else { vec![format!("{file}.nif")] };
        for f in files {
            let p = dir.join(&f);
            match fs::write(&p, format!("bs-sim {m} {}", b.preset.clone().unwrap_or_default())) {
                Ok(()) => lines.push(format!("BS_WROTE\t{}", p.display())),
                Err(e) => lines.push(format!("BS_WRITE_ERR\t{}\t{e}", p.display())),
            }
        }
    }
    if failed == 0 {
        let line = if b.sets.is_some() { "All command-line build sets processed successfully!" } else { "All group build sets processed successfully!" };
        log.push_str(&format!("[{clock}][3]\tBodySlideApp.cpp(4723): {line}\n"));
    }
    log.push_str(&format!("[{clock}][3]\tBodySlideApp.cpp(5386): BodySlide closed.\n"));
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(exe_dir.join("Log_BS.txt")) {
        let _ = f.write_all(log.as_bytes());
    }
    lines.push(format!("BS_DONE\t{failed}\tquiet={}", b.quiet));
}

/// `Mon Nov 17 10:00:00 2026` of the local time now (`Log_BS.txt`'s session header).
fn asctime_now() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: plain data filled in by the call.
    let t: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{} {} {:>2} {:02}:{:02}:{:02} {}",
        days[t.wDayOfWeek as usize % 7],
        months[(t.wMonth as usize).saturating_sub(1) % 12],
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        t.wYear
    )
}

/// `[11/16/2026 - 05:36:33PM]` of the local time now (the game's format).
fn papyrus_stamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: plain data filled in by the call.
    let t: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let (h, p) = match t.wHour {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!(
        "[{:02}/{:02}/{} - {:02}:{:02}:{:02}{p}]",
        t.wMonth, t.wDay, t.wYear, h, t.wMinute, t.wSecond
    )
}

/// `--papyrus-sim <spec>` (see the module docs).
fn papyrus_sim(spec: &str, lines: &mut Vec<String>) {
    use std::io::Write;
    let Ok(text) = fs::read_to_string(spec) else {
        lines.push(format!("PAPYRUS_SPEC_ERR\t{spec}"));
        return;
    };
    let mut dir = PathBuf::new();
    let mut log: Option<fs::File> = None;
    let mut written = 0usize;
    let mut put = |log: &mut Option<fs::File>, s: &str| {
        if let Some(f) = log.as_mut() {
            let _ = f.write_all(s.as_bytes());
            let _ = f.flush();
            written += 1;
        }
    };
    for l in text.lines() {
        let (cmd, rest) = l.split_once('|').unwrap_or((l, ""));
        match cmd {
            "dir" => {
                dir = PathBuf::from(rest);
                let _ = fs::create_dir_all(&dir);
            }
            "rotate" => {
                drop(log.take());
                for i in (0..3).rev() {
                    let from = dir.join(format!("Papyrus.{i}.log"));
                    let to = dir.join(format!("Papyrus.{}.log", i + 1));
                    if from.exists() {
                        let _ = fs::remove_file(&to);
                        let _ = fs::rename(&from, &to);
                    }
                }
                log = fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(dir.join("Papyrus.0.log"))
                    .ok();
                lines.push(format!("PAPYRUS_ROTATED\t{}", log.is_some()));
            }
            "line" => put(&mut log, &format!("{} {rest}\n", papyrus_stamp())),
            "raw" => put(&mut log, &format!("{}\n", rest.replace("\\t", "\t"))),
            "burst" => {
                let (n, t) = rest.split_once('|').unwrap_or(("1", rest));
                for k in 0..n.parse::<usize>().unwrap_or(1) {
                    let text = t.replace("{k}", &k.to_string());
                    put(&mut log, &format!("{} {text}\n", papyrus_stamp()));
                }
            }
            "sleep" => std::thread::sleep(std::time::Duration::from_millis(
                rest.parse().unwrap_or(0),
            )),
            "copy" => {
                let (from, to) = rest.split_once('|').unwrap_or((rest, ""));
                match fs::read(from).and_then(|d| fs::write(to, d)) {
                    Ok(()) => lines.push(format!("PAPYRUS_COPY\t{to}")),
                    Err(e) => lines.push(format!("PAPYRUS_COPY_ERR\t{to}\t{e}")),
                }
            }
            "" => {}
            other => lines.push(format!("PAPYRUS_UNKNOWN\t{other}")),
        }
    }
    lines.push(format!("PAPYRUS_SIM_DONE\t{written}"));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out: Option<PathBuf> = None;
    let mut pandora_log = String::from("INFO : Skyrim Patcher sim\\nINFO : Pandora Mod 1 : Sim - v.1\\n");
    let mut pandora_files: Option<String> = None;
    let mut bs = BsSim::default();
    let mut limit = 50usize;
    let mut exit = 0i32;
    let mut crashed = false;
    let mut lines: Vec<String> = vec![format!("PROBE\t{}", std::process::id())];
    let mut i = 0;
    let next = |i: &mut usize| -> String {
        *i += 1;
        args.get(*i).cloned().unwrap_or_default()
    };
    while i < args.len() {
        match args[i].as_str() {
            "--out" => out = Some(PathBuf::from(next(&mut i))),
            "--pandora-log" => pandora_log = next(&mut i),
            "--pandora-log-file" => {
                if let Ok(t) = fs::read_to_string(next(&mut i)) {
                    pandora_log = t;
                }
            }
            "--exit-from" => {
                if let Some(c) = fs::read_to_string(next(&mut i)).ok().and_then(|t| t.trim().parse().ok()) {
                    exit = c;
                }
            }
            "--pandora-files-file" => {
                if let Ok(t) = fs::read_to_string(next(&mut i)) {
                    pandora_files = Some(t.trim().to_string());
                }
            }
            "--pandora-sim" => {
                let files = next(&mut i);
                pandora_sim(pandora_files.as_deref().unwrap_or(&files), &pandora_log, &mut lines);
            }
            "--limit" => limit = next(&mut i).parse().unwrap_or(limit),
            "--exit" => exit = next(&mut i).parse().unwrap_or(0),
            "--sleep" => std::thread::sleep(std::time::Duration::from_millis(
                next(&mut i).parse().unwrap_or(0),
            )),
            "--cwd" => lines.push(format!(
                "CWD\t{}",
                std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            )),
            "--env" => {
                let k = next(&mut i);
                lines.push(format!(
                    "ENV\t{k}\t{}",
                    std::env::var(&k).unwrap_or_else(|_| "<unset>".into())
                ));
            }
            "--list" => {
                let d = next(&mut i);
                match fs::read_dir(&d) {
                    Ok(rd) => {
                        let mut names: Vec<String> = rd
                            .flatten()
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .collect();
                        names.sort_by_key(|n| n.to_lowercase());
                        lines.push(format!("LIST\t{d}\t{}", names.len()));
                        for n in names.iter().take(limit) {
                            lines.push(format!("ENTRY\t{d}\t{n}"));
                        }
                    }
                    Err(e) => lines.push(format!("LIST_ERR\t{d}\t{e}")),
                }
            }
            "--stat" => {
                let f = next(&mut i);
                match fs::File::open(&f).and_then(|h| h.metadata()) {
                    Ok(m) => lines.push(format!("FILE\t{f}\tOK\t{}", m.len())),
                    Err(e) => lines.push(format!("FILE\t{f}\tERR\t{e}")),
                }
            }
            "--read" => {
                let f = next(&mut i);
                let mut s = String::new();
                match fs::File::open(&f).and_then(|mut h| h.read_to_string(&mut s)) {
                    Ok(_) => lines.push(format!(
                        "READ\t{f}\t{}",
                        esc(s.chars().take(400).collect::<String>().as_str())
                    )),
                    Err(e) => lines.push(format!("READ_ERR\t{f}\t{e}")),
                }
            }
            "--spawn" => {
                let exe = next(&mut i);
                let a = next(&mut i);
                match std::process::Command::new(&exe)
                    .args(a.split_whitespace())
                    .spawn()
                {
                    Ok(c) => lines.push(format!("SPAWN\t{exe}\t{}", c.id())),
                    Err(e) => lines.push(format!("SPAWN\t{exe}\tERR\t{e}")),
                }
            }
            "--spawn-sep" => {
                // Like --spawn, the child's arguments joined by <sep> instead of spaces, so a
                // spawned probe can spawn one more (a tree three levels deep).
                let sep = next(&mut i);
                let exe = next(&mut i);
                let a = next(&mut i);
                let child_args: Vec<&str> = if sep.is_empty() {
                    vec![a.as_str()]
                } else {
                    a.split(sep.as_str()).filter(|t| !t.is_empty()).collect()
                };
                match std::process::Command::new(&exe).args(child_args).spawn() {
                    Ok(c) => lines.push(format!("SPAWN\t{exe}\t{}", c.id())),
                    Err(e) => lines.push(format!("SPAWN\t{exe}\tERR\t{e}")),
                }
            }
            "--create" => {
                let f = next(&mut i);
                let text = next(&mut i);
                match fs::write(&f, text.as_bytes()) {
                    Ok(()) => lines.push(format!("CREATE\t{f}\tOK")),
                    Err(e) => lines.push(format!("CREATE\t{f}\tERR\t{e}")),
                }
            }
            "--crash-if" => {
                let dir = PathBuf::from(next(&mut i));
                let sig = next(&mut i);
                let files: Vec<String> = next(&mut i).split('|').map(str::to_string).collect();
                crashed = crash_if(&dir, &sig, &files, &mut lines);
            }
            "--crash-spec" => {
                // A spec file (for paths with spaces): the log folder, the signature, then the
                // files, one per line. No spec file: no crash.
                let spec = next(&mut i);
                match fs::read_to_string(&spec) {
                    Ok(text) => {
                        let mut it = text.lines().map(str::trim).filter(|l| !l.is_empty());
                        let dir = PathBuf::from(it.next().unwrap_or_default());
                        let sig = it.next().unwrap_or_default().to_string();
                        let mut files: Vec<String> = Vec::new();
                        for l in it {
                            // `write|<file>|<text>`: what a game writes while it runs (a new
                            // file, or an existing one changed in place).
                            match l.strip_prefix("write|").and_then(|r| r.split_once('|')) {
                                Some((f, t)) => match fs::write(f, t.as_bytes()) {
                                    Ok(()) => lines.push(format!("WROTE	{f}")),
                                    Err(e) => lines.push(format!("WRITE_ERR	{f}	{e}")),
                                },
                                None => files.push(l.to_string()),
                            }
                        }
                        crashed = crash_if(&dir, &sig, &files, &mut lines);
                    }
                    Err(e) => lines.push(format!("CRASH_SPEC_ERR\t{spec}\t{e}")),
                }
            }
            // A fake BodySlide's command line (built after every other switch).
            "--groupbuild" | "-gbuild" => bs.group = Some(next(&mut i)),
            "--build" => bs.sets = Some(next(&mut i)),
            "--targetdir" => bs.target = Some(next(&mut i)),
            "--preset" => bs.preset = Some(next(&mut i)),
            "--trimorphs" => {}
            "--quiet" => bs.quiet = true,
            "--papyrus-sim" => {
                let spec = next(&mut i);
                papyrus_sim(&spec, &mut lines);
            }
            other => lines.push(format!("UNKNOWN\t{other}")),
        }
        i += 1;
        if crashed {
            break; // a crashed game does nothing more
        }
    }
    if bs.group.is_some() || bs.sets.is_some() {
        bodyslide_sim(&bs, &mut lines);
    }
    let report = lines.join("\n") + "\n";
    print!("{report}");
    if let Some(o) = out {
        let _ = fs::write(o, report.as_bytes());
    }
    if crashed {
        // EXCEPTION_ACCESS_VIOLATION as the process exit code, like a crashed game.
        std::process::exit(0xC000_0005_u32 as i32);
    }
    std::process::exit(exit);
}
