//! Built-in tools on a synthetic MO2 instance shaped like the owner's build (MO2 entries for
//! SSEEdit, Quick Auto Clean, a stale DynDOLOD path, xLODGen with `"-sse"`, Pandora and
//! BodySlide in mods, Synthesis in `tools\`). Every "tool" is a copy of `doryx-probe.exe`, so
//! the runs show what a hooked program sees and where its files land. Downloads come from a
//! loopback server (GitHub, Microsoft's .NET metadata) or the Nexus mock; nothing goes to the
//! network, nothing touches `D:\TrueAE`.

use super::*;

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;

use crate::tools::detect::ProgramsEnv;
use crate::tools::registry::Registry;
use crate::tools::{EV_TOOLS, ToolInfo, states};

/// A tiny HTTP server: GET path → body (404 otherwise).
struct Mini {
    base: String,
    routes: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Mini {
    fn start() -> Mini {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let routes: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let hits: Arc<Mutex<Vec<String>>> = Arc::default();
        let (r, h) = (routes.clone(), hits.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (r, h) = (r.clone(), h.clone());
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut buf = Vec::new();
                    let mut b = [0u8; 4096];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut b) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&b[..n]),
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let is_head = req.starts_with("HEAD ");
                    lock(&h).push(if is_head { format!("HEAD {path}") } else { path.clone() });
                    let body = lock(&r).get(&path).cloned();
                    let head = match &body {
                        Some(b) => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n", b.len()),
                        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    };
                    let _ = s.write_all(head.as_bytes());
                    if let Some(b) = body.filter(|_| !is_head) {
                        let _ = s.write_all(&b);
                    }
                    let _ = s.flush();
                });
            }
        });
        Mini { base, routes, hits }
    }

    fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
        lock(&self.routes).insert(path.to_string(), body.into());
    }

    fn hits(&self, path: &str) -> usize {
        lock(&self.hits).iter().filter(|p| *p == path).count()
    }
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in files {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

/// The fake build: paths and the probe report folder.
pub(super) struct ToolsFake {
    pub(super) base: PathBuf,
    pub(super) inst: PathBuf,
    pub(super) game: PathBuf,
    pub(super) data: PathBuf,
    pub(super) mods: PathBuf,
    pub(super) tools: PathBuf,
    pub(super) profile: PathBuf,
    pub(super) out: PathBuf,
    pub(super) sysdotnet: PathBuf,
}

fn mo2_exe(n: usize, title: &str, binary: &str, args: &str, wd: &str) -> String {
    format!(
        "{n}\\arguments={}\r\n{n}\\binary={binary}\r\n{n}\\hide=false\r\n{n}\\ownicon=false\r\n\
         {n}\\steamAppID=\r\n{n}\\title={title}\r\n{n}\\toolbar=true\r\n{n}\\workingDirectory={wd}\r\n",
        qs(args)
    )
}

pub(super) fn tools_instance(name: &str) -> ToolsFake {
    let base = scratch(name);
    let inst = base.join("inst Тест");
    let game = inst.join("Stock Game");
    let f = ToolsFake {
        data: game.join("Data"),
        mods: inst.join("mods"),
        tools: inst.join("tools"),
        profile: inst.join(r"profiles\Default"),
        out: base.join("out"),
        sysdotnet: base.join(r"Program Files\dotnet"),
        game,
        inst,
        base,
    };
    let probe = probe_exe();
    let cp = |to: PathBuf| {
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&probe, &to).unwrap();
    };
    let q = |p: &Path| format!("\"{}\"", p.display());
    // Tools: SSEEdit 4.1.5f and Quick Auto Clean 4.0.4, xLODGen, Synthesis in tools\.
    cp(f.tools.join(r"SSEEdit 4.1.5f\SSEEdit64.exe"));
    write(&f.tools.join(r"SSEEdit 4.1.5f\SSEEdit_log.txt"), "SSEEdit 4.1.5f starting session 2026-11-01\r\n");
    cp(f.tools.join(r"SSEEdit 4.0.4\SSEEditQuickAutoClean.exe"));
    cp(f.tools.join(r"xLODGen\SSELODGenx64.exe"));
    write(
        &f.tools.join(r"xLODGen\SSELODGen_log.txt"),
        "SSELODGen 4.1.5g EXTREMELY EXPERIMENTAL Terrain LOD Beta x64 (4CCB118A) starting session\r\n",
    );
    cp(f.tools.join(r"Synthesis\Synthesis.exe"));
    write(
        &f.tools.join(r"Synthesis\PipelineSettings.json"),
        "{\r\n  \"Version\": 2,\r\n  \"Profiles\": [\r\n    {\r\n      \"$type\": \"Synthesis.Bethesda.Execution.Settings.V2.SynthesisProfile, Synthesis.Bethesda.Execution\",\r\n      \"Nickname\": \"Skyrim Special Edition\",\r\n      \"TargetRelease\": \"SkyrimSE\",\r\n      \"DataPathOverride\": null,\r\n      \"Groups\": []\r\n    }\r\n  ],\r\n  \"DotNetPathOverride\": \"\",\r\n  \"BlockBuildingWithinMo2\": true\r\n}",
    );
    // Mods: BodySlide (+ its output folder setting), Pandora, outputs, DynDOLOD resources.
    let bs = f.mods.join(r"BodySlide and Outfit Studio\CalienteTools\BodySlide");
    cp(bs.join("BodySlide.exe"));
    cp(bs.join("OutfitStudio.exe"));
    write(
        &bs.join("Config.xml"),
        format!(
            "<Config>\r\n    <TargetGame>4</TargetGame>\r\n    <GameDataPath>{}\\</GameDataPath>\r\n    <OutputDataPath>{}\\</OutputDataPath>\r\n</Config>\r\n",
            f.data.display(),
            f.mods.join("Bodyslide Output ORIGINAL").display()
        ),
    );
    write(&f.mods.join(r"BodySlide and Outfit Studio\meta.ini"), "[General]\r\nmodid=201\r\nversion=5.8.2\r\n");
    fs::create_dir_all(f.mods.join("Bodyslide Output ORIGINAL")).unwrap();
    let pandora = f.mods.join("Pandora Behaviour Engine v4.4.0-beta");
    cp(pandora.join("Pandora Behaviour Engine+.exe"));
    let esc = |p: &Path| p.display().to_string().replace('\\', "\\\\");
    write(
        &pandora.join("Settings.json"),
        format!(
            "{{\n  \"games\": {{\n    \"SkyrimSE\": {{\n      \"gameDataPath\": \"{}\",\n      \"outputPath\": \"{}\"\n    }}\n  }}\n}}",
            esc(&f.data),
            esc(&f.data)
        ),
    );
    fs::create_dir_all(f.mods.join("Pandora_Output OSTIM")).unwrap();
    fs::create_dir_all(f.mods.join("Pandora_Output")).unwrap();
    write(&f.mods.join(r"DynDOLOD Resources SE\meta.ini"), "[General]\r\nmodid=52897\r\nversion=3.00\r\n");
    write(&f.mods.join(r"DynDOLOD DLL NG and Scripts\meta.ini"), "[General]\r\nmodid=97720\r\n");
    fs::create_dir_all(f.mods.join("Synthesis_Output")).unwrap();
    write(&f.mods.join(r"Base Mod\textures\a.txt"), "base a");
    write(&f.mods.join(r"Base Mod\BaseMod.esm"), tes4(true, false, &["Skyrim.esm"]));
    // Game.
    write(&f.game.join("SkyrimSE.exe"), "vanilla exe");
    write(&f.data.join("Skyrim.esm"), tes4(true, false, &[]));
    fs::create_dir_all(f.inst.join("overwrite")).unwrap();
    fs::create_dir_all(f.inst.join("downloads")).unwrap();
    fs::create_dir_all(&f.out).unwrap();
    let dyn_out = f.inst.join(r"dxmod\tool-output\dyndolod\DynDOLOD.esp");
    let exes = [
        mo2_exe(
            1,
            "SSEEdit",
            "./tools/SSEEdit 4.1.5f/SSEEdit64.exe",
            &format!(
                "--out {} --cwd --read {} --create {} made",
                q(&f.out.join("xedit.txt")),
                q(&f.data.join(r"textures\a.txt")),
                q(&f.data.join("xEdit_created.esp"))
            ),
            "./Stock Game/Data",
        ),
        mo2_exe(2, "SSEEditQuickAutoClean", "./tools/SSEEdit 4.0.4/SSEEditQuickAutoClean.exe", "", ""),
        mo2_exe(
            3,
            "DynDOLODx64",
            &format!("{}/For Modding/DynDOLOD/DynDOLODx64.exe", f.base.display().to_string().replace('\\', "/")),
            &format!("--create {} esp --out {}", q(&dyn_out), q(&f.out.join("dyndolod.txt"))),
            "",
        ),
        mo2_exe(4, "xLODGenx64", "./tools/xLODGen/SSELODGenx64.exe", "\"-sse\"", ""),
        mo2_exe(5, "Pandora Behaviour Engine+", "./mods/Pandora Behaviour Engine v4.4.0-beta/Pandora Behaviour Engine+.exe", "", ""),
        mo2_exe(6, "BodySlide x64", "./mods/BodySlide and Outfit Studio/CalienteTools/BodySlide/BodySlide.exe", "", ""),
        mo2_exe(
            7,
            "Synthesis",
            "./tools/Synthesis/Synthesis.exe",
            &format!(
                "--out {} --env DOTNET_ROOT --env PATH --env NUGET_PACKAGES --create {} esp",
                q(&f.out.join("synthesis.txt")),
                q(&f.data.join("Synthesis.esp"))
            ),
            "",
        ),
    ];
    write(
        &f.inst.join("ModOrganizer.ini"),
        format!(
            "[General]\r\ngameName=Skyrim Special Edition\r\nselected_profile=@ByteArray(Default)\r\n\
             gamePath=@ByteArray({})\r\nversion=2.5.2\r\n\r\n[customExecutables]\r\nsize={}\r\n{}",
            qs(&f.game.display().to_string()),
            exes.len(),
            exes.concat()
        ),
    );
    write(
        &f.profile.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+Synthesis_Output\r\n+Pandora_Output OSTIM\r\n\
         -Pandora_Output\r\n+Bodyslide Output ORIGINAL\r\n-DynDOLOD DLL NG and Scripts\r\n+DynDOLOD Resources SE\r\n\
         +Pandora Behaviour Engine v4.4.0-beta\r\n+BodySlide and Outfit Studio\r\n+Base Mod\r\n",
    );
    write(&f.profile.join("plugins.txt"), "# This file was automatically generated by Mod Organizer.\r\n*BaseMod.esm\r\n");
    write(&f.profile.join("loadorder.txt"), "# This file was automatically generated by Mod Organizer.\r\nSkyrim.esm\r\nBaseMod.esm\r\n");
    write(&f.profile.join("settings.ini"), "[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\nAutomaticArchiveInvalidation=false\r\n");
    write(&f.profile.join("Skyrim.ini"), "[General]\r\nsLanguage=RUSSIAN\r\n");
    // This "PC": .NET runtimes 6/8/9/10 without an SDK, Visual C++ present.
    for (fw, v) in [
        ("Microsoft.NETCore.App", "6.0.11"),
        ("Microsoft.NETCore.App", "8.0.21"),
        ("Microsoft.NETCore.App", "9.0.20"),
        ("Microsoft.NETCore.App", "10.0.1"),
        ("Microsoft.WindowsDesktop.App", "10.0.1"),
    ] {
        fs::create_dir_all(f.sysdotnet.join("shared").join(fw).join(v)).unwrap();
    }
    write(&f.sysdotnet.join("dotnet.exe"), "host");
    backdate(&f.base);
    f
}

/// Makes every file below `dir` an hour old (write and creation time), so the guard's run window
/// sees only what a run itself writes.
pub(super) fn backdate(dir: &Path) {
    use std::os::windows::fs::FileTimesExt;
    let t = std::time::SystemTime::now() - Duration::from_secs(3600);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
            f.set_times(fs::FileTimes::new().set_modified(t).set_accessed(t).set_created(t)).unwrap();
        }
    }
}

pub(super) fn tools_core(f: &ToolsFake) -> (Arc<Core>, EventLog) {
    let (sink, log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths {
                data_dir: f.base.join("dxmod-data"),
                usvfs_dir: PathBuf::from(env!("DXMOD_USVFS_SOURCE")),
                helper_exe: helpers_dir().join(doryx_vfs::HELPER_EXE),
            },
            user_dirs: Some(UserDirs {
                my_games: f.base.join(r"docs\My Games\Skyrim Special Edition"),
                local_app_data: f.base.join(r"lad\Skyrim Special Edition"),
            }),
        },
        sink,
    );
    fs::create_dir_all(f.base.join(r"docs\My Games\Skyrim Special Edition")).unwrap();
    fs::create_dir_all(f.base.join(r"lad\Skyrim Special Edition")).unwrap();
    *lock(&core.tools.programs) = Some(ProgramsEnv {
        dotnet_roots: vec![f.sysdotnet.clone(), f.tools.join("dotnet")],
        vcredist: true,
    });
    core.mark_ready();
    core.open_instance(&f.inst.display().to_string()).unwrap();
    assert!(core.wait_background(Duration::from_secs(60)));
    (core, log)
}

pub(super) fn tool<'a>(list: &'a [ToolInfo], id: &str) -> &'a ToolInfo {
    list.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no {id}"))
}

fn tool_events(log: &EventLog) -> Vec<Vec<ToolInfo>> {
    lock(log)
        .iter()
        .filter(|(n, _)| n == EV_TOOLS)
        .map(|(_, v)| {
            v.as_array()
                .unwrap()
                .iter()
                .map(|t| ToolInfo {
                    id: t["id"].as_str().unwrap().into(),
                    name: String::new(),
                    purpose: String::new(),
                    state: match t["state"].as_str().unwrap() {
                        "running" => "running",
                        "ready" => "ready",
                        "missing" => "missing",
                        "update" => "update",
                        _ => "needs-setup",
                    },
                    version: None,
                    latest: None,
                    path: None,
                    source: None,
                    executable_title: None,
                    arguments: String::new(),
                    output_mod: t["outputMod"].as_str().map(str::to_string),
                    suggested_output_mod: None,
                    problems: Vec::new(),
                    requires: Vec::new(),
                    download: None,
                    last_run: None,
                    needs_prepare: t["needsPrepare"].as_bool().unwrap(),
                    regen: None,
                })
                .collect()
        })
        .collect()
}

#[test]
fn detection_arguments_and_states_on_a_build_like_the_owners() {
    let f = tools_instance("tools-detect");
    let (core, _log) = tools_core(&f);
    let list = core.list_tools().unwrap();
    let ids: Vec<&str> = list.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, crate::tools::registry::TOOL_IDS);
    let data = f.data.display().to_string();

    let x = tool(&list, "xedit");
    assert_eq!((x.state, x.source, x.version.as_deref()), ("ready", Some("mo2"), Some("4.1.5f")), "{x:?}");
    assert_eq!(x.executable_title.as_deref(), Some("SSEEdit"));
    assert!(x.arguments.starts_with("--out "), "the user's MO2 arguments come first: {}", x.arguments);
    assert!(x.arguments.ends_with(&format!(" -D:\"{data}\\\"")), "{}", x.arguments);
    assert_eq!(x.suggested_output_mod.as_deref(), Some("xEdit Output"));
    assert!(x.download.is_none(), "no download for a ready tool");

    let qac = tool(&list, "xedit-autoclean");
    assert_eq!((qac.state, qac.version.as_deref()), ("ready", Some("4.0.4")), "{qac:?}");
    assert!(qac.path.as_deref().unwrap().ends_with(r"SSEEdit 4.0.4\SSEEditQuickAutoClean.exe"));
    assert_eq!(qac.arguments, format!("-D:\"{data}\\\""), "the exe name selects SSE and QAC");

    let bs = tool(&list, "bodyslide");
    assert_eq!((bs.state, bs.source, bs.version.as_deref()), ("ready", Some("mo2"), Some("5.8.2")), "{bs:?}");
    assert_eq!(bs.output_mod.as_deref(), Some("Bodyslide Output ORIGINAL"), "from BodySlide's own Config.xml");
    assert_eq!(bs.arguments, "");
    let os = tool(&list, "outfitstudio");
    assert_eq!((os.state, os.source), ("ready", Some("mod")), "{os:?}");

    let p = tool(&list, "pandora");
    assert_eq!((p.state, p.version.as_deref()), ("ready", Some("4.4.0-beta")), "{p:?}");
    assert_eq!(p.arguments, format!("--tesv:\"{}\"", f.game.display()));
    assert_eq!(p.output_mod, None, "Settings.json writes into the virtual Data");
    assert_eq!(p.suggested_output_mod.as_deref(), Some("Pandora_Output OSTIM"), "the enabled output mod");

    let d = tool(&list, "dyndolod");
    assert_eq!(d.state, "missing", "{d:?}");
    assert_eq!(d.executable_title.as_deref(), Some("DynDOLODx64"));
    assert!(d.problems.iter().any(|p| p.contains("For Modding") && p.contains("такого файла нет")), "{:?}", d.problems);
    assert!(d.problems.iter().any(|p| p.contains("DynDOLOD DLL NG and Scripts") && p.contains("выключен")), "{:?}", d.problems);
    assert!(!d.problems.iter().any(|p| p.contains("Resources")), "Resources SE is enabled: {:?}", d.problems);
    assert_eq!(d.requires[..2], ["DynDOLOD Resources SE".to_string(), "DynDOLOD DLL NG and Scripts".to_string()]);
    let dl = d.download.as_ref().expect("a missing tool offers its download");
    assert_eq!((dl.site.as_str(), dl.install_as.as_str(), dl.premium_only), ("nexus", "tool", true));
    assert_eq!(dl.url, "https://www.nexusmods.com/skyrimspecialedition/mods/68518");
    assert_eq!(tool(&list, "texgen").state, "missing");

    let l = tool(&list, "xlodgen");
    assert_eq!((l.state, l.version.as_deref()), ("ready", Some("4.1.5g")), "{l:?}");
    let out_dir = f.inst.join(r"dxmod\tool-output\xlodgen");
    assert_eq!(
        l.arguments,
        format!("\"-sse\" -d:\"{data}\\\" -o:\"{}\\\"", out_dir.display()),
        "the quoted \"-sse\" of MO2 is kept, no second -sse"
    );
    assert_eq!(l.suggested_output_mod.as_deref(), Some("xLODGen_Output"));

    let s = tool(&list, "synthesis");
    assert_eq!((s.state, s.source), ("needs-setup", Some("mo2")), "{s:?}");
    assert_eq!(s.problems, ["нужен .NET SDK 5 или новее (на ПК только среды выполнения 6/8/9/10)"]);
    assert_eq!(s.output_mod, None);
    assert_eq!(s.suggested_output_mod.as_deref(), Some("Synthesis_Output"));

    // A user path wins; a wrong one is reported.
    let alt = f.base.join(r"elsewhere\SSEEdit64.exe");
    fs::create_dir_all(alt.parent().unwrap()).unwrap();
    fs::copy(probe_exe(), &alt).unwrap();
    let x = core.set_tool_path("xedit", &alt.display().to_string()).unwrap();
    assert_eq!((x.source, x.path.as_deref()), (Some("user"), Some(alt.display().to_string().as_str())));
    assert_eq!(x.executable_title.as_deref(), Some("SSEEdit"), "still the MO2 entry (its arguments, its output mod)");
    assert!(core.set_tool_path("xedit", r"C:\no\such.exe").unwrap_err().0.contains("не найден"));
    let stored = fs::read_to_string(f.inst.join(r"dxmod\tools.json")).unwrap();
    assert!(stored.contains("userPath"), "{stored}");
    fs::remove_file(&alt).unwrap();
    core.tools_changed(); // the cache of the list is short-lived; a later look sees the change
    let x = tool(&core.list_tools().unwrap(), "xedit").clone();
    assert_eq!(x.source, Some("mo2"), "a vanished user path falls back to MO2");
    assert!(x.problems.iter().any(|p| p.contains("больше не существует")), "{:?}", x.problems);
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

#[test]
fn the_output_mod_is_written_like_mo2_and_created_when_missing() {
    let f = tools_instance("tools-output");
    let (core, _log) = tools_core(&f);
    let settings_before = fs::read(f.profile.join("settings.ini")).unwrap();
    let x = core.set_tool_output_mod("xedit", Some("xEdit Output")).unwrap();
    assert_eq!(x.output_mod.as_deref(), Some("xEdit Output"));
    assert_eq!(x.suggested_output_mod, None);
    let settings = fs::read_to_string(f.profile.join("settings.ini")).unwrap();
    assert_eq!(
        settings,
        format!("{}\r\n[custom_overwrites]\r\nSSEEdit=xEdit Output\r\n", String::from_utf8_lossy(&settings_before))
    );
    let meta = fs::read_to_string(f.mods.join(r"xEdit Output\meta.ini")).unwrap();
    assert_eq!(meta, crate::tools::overwrites::empty_mod_meta_ini());
    let modlist = fs::read_to_string(f.profile.join("modlist.txt")).unwrap();
    let first = modlist.lines().find(|l| !l.starts_with('#')).unwrap();
    assert_eq!(first, "+xEdit Output", "new output mod at the highest priority, enabled");
    // The backup of the profile has settings.ini as it was.
    let backups: Vec<PathBuf> = fs::read_dir(f.inst.join(r"dxmod\backups"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("settings.ini").is_file())
        .collect();
    assert!(!backups.is_empty());
    assert!(backups.iter().any(|b| fs::read(b.join("settings.ini")).unwrap() == settings_before));
    assert!(core.list_mods().unwrap().iter().any(|m| m.name == "xEdit Output" && m.enabled));

    // An existing disabled mod is enabled, not created again.
    let pandora_json = f.mods.join(r"Pandora Behaviour Engine v4.4.0-beta\Settings.json");
    let pandora_before = fs::read_to_string(&pandora_json).unwrap();
    let p = core.set_tool_output_mod("pandora", Some("Pandora_Output")).unwrap();
    assert_eq!(p.output_mod.as_deref(), Some("Pandora_Output"));
    assert!(fs::read_to_string(f.profile.join("modlist.txt")).unwrap().contains("+Pandora_Output\r\n"));
    let s = fs::read_to_string(f.profile.join("settings.ini")).unwrap();
    assert!(s.ends_with("[custom_overwrites]\r\nSSEEdit=xEdit Output\r\nPandora%20Behaviour%20Engine%2B=Pandora_Output\r\n"), "{s}");
    // Pandora wrote into the virtual Data: now its own setting points at the mod's REAL folder
    // (through the VFS it would rewrite other mods' files in place); the Data folder stays.
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&pandora_json).unwrap()).unwrap();
    assert_eq!(v["games"]["SkyrimSE"]["outputPath"], f.mods.join("Pandora_Output").display().to_string());
    assert_eq!(v["games"]["SkyrimSE"]["gameDataPath"], f.data.display().to_string());
    let backups_of = |name: &str| -> Vec<PathBuf> {
        fs::read_dir(f.inst.join(r"dxmod\backups\tools"))
            .unwrap()
            .flatten()
            .map(|e| e.path().join(name))
            .filter(|p| p.is_file())
            .collect()
    };
    assert_eq!(backups_of("Settings.json").len(), 1);
    assert_eq!(fs::read_to_string(&backups_of("Settings.json")[0]).unwrap(), pandora_before);

    // BodySlide writes where its Config.xml says: that setting follows the choice (backed up).
    let cfg = f.mods.join(r"BodySlide and Outfit Studio\CalienteTools\BodySlide\Config.xml");
    let cfg_before = fs::read_to_string(&cfg).unwrap();
    let b = core.set_tool_output_mod("bodyslide", Some("Bodyslide Output OSTIM")).unwrap();
    assert_eq!(b.output_mod.as_deref(), Some("Bodyslide Output OSTIM"));
    let cfg_after = fs::read_to_string(&cfg).unwrap();
    assert_eq!(
        cfg_after,
        cfg_before.replace("Bodyslide Output ORIGINAL", "Bodyslide Output OSTIM"),
        "only <OutputDataPath> changed"
    );
    assert_eq!(backups_of("Config.xml").len(), 1);
    assert_eq!(fs::read_to_string(&backups_of("Config.xml")[0]).unwrap(), cfg_before);
    assert!(f.mods.join("Bodyslide Output OSTIM").is_dir());

    // Back to overwrite: the MO2 entries are removed, the file is MO2's again. BodySlide and
    // Pandora write into the REAL overwrite folder (never through the virtual Data, where they
    // would rewrite other mods' files); the tools say nothing more about it (no problem).
    core.set_tool_output_mod("xedit", None).unwrap();
    core.set_tool_output_mod("pandora", None).unwrap();
    core.set_tool_output_mod("bodyslide", None).unwrap();
    assert_eq!(fs::read(f.profile.join("settings.ini")).unwrap(), settings_before);
    let ow = f.inst.join("overwrite");
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&pandora_json).unwrap()).unwrap();
    assert_eq!(v["games"]["SkyrimSE"]["outputPath"], ow.display().to_string(), "the real overwrite");
    assert_eq!(v["games"]["SkyrimSE"]["gameDataPath"], f.data.display().to_string());
    let cfg_now = fs::read_to_string(&cfg).unwrap();
    assert!(cfg_now.contains(&format!("<OutputDataPath>{}\\</OutputDataPath>", ow.display())), "{cfg_now}");
    core.tools_changed();
    let list = core.list_tools().unwrap();
    for id in ["pandora", "bodyslide"] {
        let t = tool(&list, id);
        assert_eq!(t.output_mod, None, "{id}");
        assert!(!t.problems.iter().any(|p| p.contains("не в мод сборки")), "{id}: {:?}", t.problems);
    }
    assert!(core.set_tool_output_mod("xedit", Some("overwrite")).is_err());
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

#[test]
fn runs_through_the_vfs_land_in_the_output_mod() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let f = tools_instance("tools-run");
    let (core, log) = tools_core(&f);
    let game_before = tree(&f.game);
    core.set_tool_output_mod("xedit", Some("xEdit Output")).unwrap();

    // xEdit (a probe): reads the virtual Data, creates a plugin there.
    let r = core.run_tool("xedit").unwrap();
    assert_eq!(r.exit_code, Some(0));
    assert_eq!(r.output_mod.as_deref(), Some("xEdit Output"));
    assert_eq!((r.new_files, r.changed_files), (1, 0), "{r:?}");
    assert_eq!(r.message, "SSEEdit: создан xEdit_created.esp в «xEdit Output» (1 новый файл).");
    assert_eq!(fs::read_to_string(f.mods.join(r"xEdit Output\xEdit_created.esp")).unwrap(), "made");
    assert!(!f.data.join("xEdit_created.esp").exists(), "the game's Data stays clean");
    assert!(!f.inst.join(r"overwrite\xEdit_created.esp").exists());
    let rep = f.out.join("xedit.txt");
    assert_eq!(
        probe_value(&rep, "READ", &f.data.join(r"textures\a.txt").display().to_string()).as_deref(),
        Some("base a"),
        "the tool sees the mods in the virtual Data"
    );
    let text = fs::read_to_string(&rep).unwrap();
    assert!(
        text.lines().any(|l| l.starts_with("UNKNOWN\t-D:") && l.contains(&*f.data.display().to_string())),
        "the -D: switch reached the tool:\n{text}"
    );
    let cwd = text.lines().find(|l| l.starts_with("CWD\t")).unwrap();
    assert!(cwd.to_lowercase().ends_with(r"stock game\data"), "the MO2 working folder: {cwd}");
    // The game state was busy (the game cannot start), the tool was announced as running.
    let st = game_states(&log);
    assert!(st.iter().any(|v| v["state"] == "running" && v["exe"] == "SSEEdit"), "{st:?}");
    assert!(st.last().is_some_and(|v| v["state"] == "exited"));
    let ev = tool_events(&log);
    assert!(ev.iter().any(|l| tool(l, "xedit").state == "running"));
    assert_eq!(tool(ev.last().unwrap(), "xedit").state, "ready");
    let after = tool(&core.list_tools().unwrap(), "xedit").clone();
    let last = after.last_run.expect("lastRun kept");
    assert_eq!((last.exit_code, last.new_files, last.changed_files), (Some(0), 1, 0));
    assert!(fs::read_to_string(f.inst.join(r"dxmod\tools.json")).unwrap().contains("lastRun"));
    // The new plugin is in the list now (the profile was read again).
    assert!(core.list_plugins().unwrap().iter().any(|p| p.name == "xEdit_created.esp"));
    // A second run changes the file: counted as changed.
    let r = core.run_tool("xedit").unwrap();
    assert_eq!((r.new_files, r.changed_files), (0, 1), "{r:?}");
    assert!(r.message.contains("обновлён xEdit_created.esp"), "{}", r.message);

    // DynDOLOD (a probe in tools\DynDOLOD) writes into DXMod's -o: folder; the file is moved
    // into the output mod (created), nothing stays in the staging folder.
    let dyn_exe = f.tools.join(r"DynDOLOD\DynDOLODx64.exe");
    fs::create_dir_all(dyn_exe.parent().unwrap()).unwrap();
    fs::copy(probe_exe(), &dyn_exe).unwrap();
    core.tools_changed();
    let d = tool(&core.list_tools().unwrap(), "dyndolod").clone();
    assert_eq!((d.source, d.executable_title.as_deref()), (Some("tools"), Some("DynDOLODx64")));
    assert!(d.arguments.contains(" -sse -d:\""), "{}", d.arguments);
    core.set_tool_output_mod("dyndolod", Some("DynDOLOD_Output")).unwrap();
    let r = core.run_tool("dyndolod").unwrap();
    assert_eq!((r.new_files, r.output_mod.as_deref()), (1, Some("DynDOLOD_Output")), "{r:?}");
    assert_eq!(fs::read_to_string(f.mods.join(r"DynDOLOD_Output\DynDOLOD.esp")).unwrap(), "esp");
    assert!(crate::tools::run::snapshot_files(&f.inst.join(r"dxmod\tool-output\dyndolod")).is_empty());
    let drep = fs::read_to_string(f.out.join("dyndolod.txt")).unwrap();
    assert!(drep.contains("UNKNOWN\t-sse"), "{drep}");
    // A second run: the previous output (with a file put there by hand) goes to dxmod\replaced
    // before the tool starts, so old and new output never mix; leftovers of an older DXMod
    // (`<id>-old …`) go there too. Nothing is deleted.
    write(&f.mods.join(r"DynDOLOD_Output\old_lod.dds"), "old");
    let stale = f.inst.join(r"dxmod\tool-output\dyndolod-old 2026-01-01_00-00-00");
    write(&stale.join("left.txt"), "left");
    let r = core.run_tool("dyndolod").unwrap();
    assert_eq!((r.new_files, r.changed_files), (1, 0), "{r:?}");
    assert!(r.message.contains("Прежний вывод мода перенесён"), "{}", r.message);
    assert!(!f.mods.join(r"DynDOLOD_Output\old_lod.dds").exists(), "old output out of the mod");
    assert!(f.mods.join(r"DynDOLOD_Output\meta.ini").is_file(), "the mod's meta.ini stays");
    assert_eq!(fs::read_to_string(f.mods.join(r"DynDOLOD_Output\DynDOLOD.esp")).unwrap(), "esp");
    let replaced = f.inst.join(r"dxmod\replaced");
    let names: Vec<String> = fs::read_dir(&replaced).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let prev = names.iter().find(|n| n.starts_with("DynDOLOD_Output ")).unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(fs::read_to_string(replaced.join(prev).join("old_lod.dds")).unwrap(), "old");
    assert!(replaced.join(prev).join("DynDOLOD.esp").is_file(), "the previous run's output kept");
    assert!(!stale.exists());
    let swept = names.iter().find(|n| n.starts_with("dyndolod output ") && n.ends_with("dyndolod-old 2026-01-01_00-00-00"));
    assert!(swept.is_some_and(|n| replaced.join(n).join("left.txt").is_file()), "{names:?}");

    // Synthesis with DXMod's portable SDK: DOTNET_ROOT and PATH point at it, its profile got
    // the build's Data folder (backed up), the output goes to overwrite (none chosen).
    let sdk = f.tools.join("dotnet");
    write(&sdk.join("dotnet.exe"), "host");
    fs::create_dir_all(sdk.join(r"sdk\10.0.404")).unwrap();
    core.tools_changed();
    let s = tool(&core.list_tools().unwrap(), "synthesis").clone();
    assert_eq!(s.state, "ready", "{:?}", s.problems);
    let r = core.run_tool("synthesis").unwrap();
    assert_eq!((r.new_files, r.output_mod.as_deref()), (1, None), "{r:?}");
    assert!(f.inst.join(r"overwrite\Synthesis.esp").is_file());
    assert!(r.message.contains("В профиле Synthesis указана папка Data сборки"), "{}", r.message);
    let srep = f.out.join("synthesis.txt");
    assert_eq!(probe_value(&srep, "ENV", "DOTNET_ROOT").as_deref(), Some(sdk.display().to_string().as_str()));
    assert!(probe_value(&srep, "ENV", "PATH").unwrap().starts_with(&format!("{};", sdk.display())));
    assert!(probe_value(&srep, "ENV", "NUGET_PACKAGES").unwrap().starts_with(&*sdk.display().to_string()));
    let pipeline = fs::read_to_string(f.tools.join(r"Synthesis\PipelineSettings.json")).unwrap();
    let want = serde_json::to_string(&f.data.display().to_string()).unwrap();
    assert!(pipeline.contains(&format!("\"DataPathOverride\": {want}")), "{pipeline}");
    assert!(pipeline.contains("\"BlockBuildingWithinMo2\": true"), "the rest stays");

    assert_eq!(tree(&f.game), game_before, "Stock Game exactly as before (Root cleared)");
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(!core.events.game().is_busy());
    assert!(core.run_tool("texgen").unwrap_err().0.contains("не найден"));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

#[test]
fn a_failed_folder_run_keeps_the_previous_output_and_shared_output_mods_are_refused() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let f = tools_instance("tools-failed");
    // DynDOLOD (a probe) writes a partial plugin into its -o: folder, then exits with code 1.
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    assert_eq!(text.matches(" esp --out ").count(), 1);
    write(&ini, text.replace(" esp --out ", " partial --exit 1 --out "));
    let dyn_exe = f.tools.join(r"DynDOLOD\DynDOLODx64.exe");
    fs::create_dir_all(dyn_exe.parent().unwrap()).unwrap();
    fs::copy(probe_exe(), &dyn_exe).unwrap();
    let (core, _log) = tools_core(&f);
    core.set_tool_output_mod("dyndolod", Some("DynDOLOD_Output")).unwrap();
    let out = f.mods.join("DynDOLOD_Output");
    write(&out.join("DynDOLOD.esp"), "previous");
    write(&out.join(r"textures\lod.dds"), "previous lod");
    let r = core.run_tool("dyndolod").unwrap();
    assert_eq!(r.exit_code, Some(1));
    assert_eq!((r.new_files, r.changed_files), (0, 0), "{r:?}");
    assert!(r.message.starts_with("DynDOLOD завершился с кодом 1, поэтому его вывод не принят."), "{}", r.message);
    assert!(r.message.contains("Прежний вывод в «DynDOLOD_Output» остался как был."), "{}", r.message);
    assert!(r.message.contains("Неполный вывод этого запуска (1 файл) перенесён в"), "{}", r.message);
    // The previous output is active again, the partial one is kept aside, nothing is lost.
    assert_eq!(fs::read_to_string(out.join("DynDOLOD.esp")).unwrap(), "previous");
    assert_eq!(fs::read_to_string(out.join(r"textures\lod.dds")).unwrap(), "previous lod");
    assert!(out.join("meta.ini").is_file());
    let replaced = f.inst.join(r"dxmod\replaced");
    let names: Vec<String> = fs::read_dir(&replaced).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let failed = names.iter().find(|n| n.starts_with("DynDOLOD_Output failed ")).unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(fs::read_to_string(replaced.join(failed).join("DynDOLOD.esp")).unwrap(), "partial");
    assert!(r.message.contains(&*replaced.join(failed).display().to_string()), "{}", r.message);
    assert!(!names.iter().any(|n| n.starts_with("DynDOLOD_Output ") && !n.contains("failed")), "the previous output went back: {names:?}");
    assert!(crate::tools::run::snapshot_files(&f.inst.join(r"dxmod\tool-output\dyndolod")).is_empty());
    let last = tool(&core.list_tools().unwrap(), "dyndolod").last_run.clone().unwrap();
    assert_eq!((last.exit_code, last.new_files, last.changed_files), (Some(1), 0, 0));

    // xLODGen (a probe that writes nothing, exit 0): the previous output comes back and is not
    // counted as new.
    core.set_tool_output_mod("xlodgen", Some("xLODGen_Output")).unwrap();
    let xo = f.mods.join("xLODGen_Output");
    write(&xo.join(r"meshes\terrain\a.btr"), "terrain");
    let r = core.run_tool("xlodgen").unwrap();
    assert_eq!((r.exit_code, r.new_files, r.changed_files), (Some(0), 0, 0), "{r:?}");
    assert!(r.message.contains("новых и изменённых файлов в «xLODGen_Output» нет"), "{}", r.message);
    assert!(r.message.contains("Прежний вывод остался в «xLODGen_Output» без изменений."), "{}", r.message);
    assert_eq!(fs::read_to_string(xo.join(r"meshes\terrain\a.btr")).unwrap(), "terrain");

    // One output mod for TexGen and DynDOLOD (or another tool and a folder tool) is refused.
    let e = core.set_tool_output_mod("texgen", Some("dyndolod_output")).unwrap_err();
    assert!(e.0.contains("общий с DynDOLOD") && e.0.contains("разные моды"), "{e}");
    let e = core.set_tool_output_mod("xedit", Some("DynDOLOD_Output")).unwrap_err();
    assert!(e.0.contains("общий с DynDOLOD"), "{e}");
    assert_eq!(tool(&core.list_tools().unwrap(), "xedit").output_mod, None, "nothing written");
    // Shared in MO2's settings already: shown as a problem, the folder tool is not started.
    core.write_custom_overwrite("SSEEdit", Some("DynDOLOD_Output")).unwrap();
    core.tools_changed();
    let list = core.list_tools().unwrap();
    for id in ["dyndolod", "xedit"] {
        let t = tool(&list, id);
        assert!(t.problems.iter().any(|p| p.contains("«DynDOLOD_Output» общий с")), "{id}: {:?}", t.problems);
        assert_eq!(t.state, "needs-setup");
    }
    let rep = f.out.join("dyndolod.txt");
    let _ = fs::remove_file(&rep);
    let e = core.run_tool("dyndolod").unwrap_err();
    assert!(e.0.starts_with("DynDOLOD не запущен: мод для вывода «DynDOLOD_Output» общий с SSEEdit"), "{e}");
    assert!(!rep.exists(), "not started");
    assert_eq!(fs::read_to_string(out.join("DynDOLOD.esp")).unwrap(), "previous", "the mod untouched");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

pub(super) const HORSE: &str = r"meshes\actors\horse\characters\horse.hkx";
pub(super) const MASTER: &str = r"meshes\actors\character\behaviors\0_master.hkx";
pub(super) const VAMP: &str = r"meshes\actors\vampirelord\behaviors\vampirelord.hkx";
pub(super) const OAR: &str = r"meshes\actors\character\animations\OpenAnimationReplacer\XPMSE\a.hkx";
pub(super) const ACTIVE: &str = "[\r\n  {\r\n    \"code\": \"tkds\",\r\n    \"active\": true,\r\n    \"priority\": 1\r\n  }\r\n]";

/// The tools build plus two mods with files Pandora rewrites (`Horsepower`, `Precision
/// Creatures`, below the output mod), Pandora's previous output in «Pandora_Output OSTIM» with a
/// `PreviousOutput.txt` of absolute virtual Data paths (as Pandora writes it through the VFS),
/// and the Pandora probe started with `pandora_args`.
pub(super) fn pandora_instance(name: &str, pandora_args: &str) -> ToolsFake {
    let f = tools_instance(name);
    let out = f.mods.join("Pandora_Output OSTIM");
    // Pandora's template (what it may write: `meshes\<path inside it>`).
    let template = f.mods.join(r"Pandora Behaviour Engine v4.4.0-beta\Pandora_Engine\Skyrim\Template");
    for rel in [HORSE, MASTER, VAMP] {
        write(&template.join(rel.strip_prefix("meshes\\").unwrap()), "template");
    }
    write(&f.mods.join("Horsepower").join(HORSE), "horsepower original");
    write(&f.mods.join("Precision Creatures").join(VAMP), "precision original");
    write(&out.join(MASTER), "previous pandora output");
    write(&out.join(OAR), "own oar output");
    write(&out.join(r"Pandora_Engine\ActiveMods.json"), ACTIVE);
    write(
        &out.join(r"Pandora_Engine\PreviousOutput.txt"),
        format!("{}\r\n{}\r\n", f.data.join(MASTER).display(), f.data.join(HORSE).display()),
    );
    let modlist = f.profile.join("modlist.txt");
    let text = fs::read_to_string(&modlist).unwrap();
    write(&modlist, format!("{text}+Horsepower\r\n+Precision Creatures\r\n"));
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    assert_eq!(text.matches("5\\arguments=\r\n").count(), 1);
    write(&ini, text.replace("5\\arguments=\r\n", &format!("5\\arguments={}\r\n", qs(pandora_args))));
    backdate(&f.base);
    f
}

pub(super) fn sim_files() -> String {
    [HORSE, MASTER, VAMP, OAR].join("|")
}

pub(super) fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The probe report's values of one kind (`PSIM_DELETED` …), in order.
pub(super) fn probe_values(report: &Path, kind: &str) -> Vec<String> {
    read(report)
        .lines()
        .filter_map(|l| l.strip_prefix(&format!("{kind}\t")).map(str::to_string))
        .collect()
}

/// Pandora (a probe doing what Pandora 4.4.0-beta does with its folders) with an output mod: its
/// own setting points at the mod's REAL folder, the mod is not in the run's VFS (Pandora does not
/// see its previous output), the previous-output list no longer names virtual Data paths, the
/// patch selection is found, and no other mod changes.
#[test]
fn pandora_writes_into_the_real_output_folder_and_leaves_other_mods_alone() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let pre = scratch("tools-pandora-real-report");
    let report = pre.join("pandora.txt");
    let f = pandora_instance("tools-pandora-real", &format!("--out {} --pandora-sim {}", q(&report), sim_files()));
    let out = f.mods.join("Pandora_Output OSTIM");
    // The owner's Pandora entry also had an output switch: `-o:"<the virtual Data>"`.
    let ini = f.inst.join("ModOrganizer.ini");
    let text = read(&ini);
    let o_switch = format!("-o:\"{}\"", f.data.display());
    write(&ini, text.replace(&qs(&sim_files()), &qs(&format!("{} {o_switch}", sim_files()))));
    backdate(&f.base);
    let data_before = tree(&f.data);
    let settings_json = f.mods.join(r"Pandora Behaviour Engine v4.4.0-beta\Settings.json");
    let (core, _log) = tools_core(&f);
    // The owner's state: MO2's output mod chosen for the title, Pandora's own setting still on
    // the virtual Data.
    core.write_custom_overwrite("Pandora Behaviour Engine+", Some("Pandora_Output OSTIM")).unwrap();
    core.tools_changed();
    let r = core.run_tool("pandora").unwrap();
    assert_eq!((r.exit_code, r.output_mod.as_deref()), (Some(0), Some("Pandora_Output OSTIM")), "{r:?}");
    assert!(r.changed_in_other_mods.is_empty(), "{r:?}");
    assert!(!r.message.contains("Внимание"), "{}", r.message);
    // Said once: Pandora's own setting changed (with its backup), the list moved (one of its two
    // files would have been deleted in another mod), the output switch removed for this run.
    assert!(
        r.message.contains(&format!(
            "В собственных настройках Pandora Behaviour Engine+ (Settings.json) папка вывода теперь {} (было: {}): \
             он пишет прямо в неё",
            out.display(),
            f.data.display()
        )),
        "{}",
        r.message
    );
    assert!(r.message.contains("Копия прежнего файла — "), "{}", r.message);
    assert!(
        r.message.contains("переведён на папку вывода «Pandora_Output OSTIM»: перед сборкой Pandora удаляет файлы из \
             этого списка, и через виртуальную Data часть из них (1 из 2) удалилась бы в других модах."),
        "{}",
        r.message
    );
    assert!(
        r.message.contains(&format!(
            "Ключ вывода «{o_switch}» убран из аргументов Pandora Behaviour Engine+ на этот запуск: вывод идёт только в \
             «Pandora_Output OSTIM»."
        )),
        "{}",
        r.message
    );
    assert!(!read(&report).contains("UNKNOWN\t-o"), "the switch never reached Pandora");
    // Pandora's paths: Data is the virtual one, the output is the mod's real folder.
    assert_eq!(probe_values(&report, "PSIM_DATA"), [f.data.display().to_string()]);
    assert_eq!(probe_values(&report, "PSIM_OUT"), [out.display().to_string()]);
    let v: serde_json::Value = serde_json::from_str(&read(&settings_json)).unwrap();
    assert_eq!(v["games"]["SkyrimSE"]["outputPath"], out.display().to_string());
    // The output mod is not in this run's VFS: its own previous output is invisible, other mods are.
    let sees: Vec<String> = probe_values(&report, "PSIM_SEES");
    assert!(sees.contains(&format!("{MASTER}\tfalse")) && sees.contains(&format!("{OAR}\tfalse")), "{sees:?}");
    assert!(sees.contains(&format!("{HORSE}\ttrue")) && sees.contains(&format!("{VAMP}\ttrue")), "{sees:?}");
    // The patch selection was found where Pandora looks for it (the output folder).
    assert!(probe_values(&report, "PSIM_ACTIVE")[0].contains("tkds"));
    // Deletions of the previous output happened inside the output folder only.
    let deleted = probe_values(&report, "PSIM_DELETED");
    assert_eq!(deleted, [out.join(MASTER).display().to_string()], "{deleted:?}");
    // Other mods untouched; the output mod has every file.
    assert_eq!(read(&f.mods.join("Horsepower").join(HORSE)), "horsepower original");
    assert_eq!(read(&f.mods.join("Precision Creatures").join(VAMP)), "precision original");
    for rel in [HORSE, MASTER, VAMP, OAR] {
        assert_eq!(read(&out.join(rel)), format!("pandora-sim {rel}"));
    }
    assert_eq!(tree(&f.data), data_before, "the game's Data stays clean");
    assert!(!f.inst.join(r"overwrite\Engine.log").exists() && out.join("Engine.log").is_file());
    // The old list (virtual Data paths) is backed up; the new one names the output folder.
    let tools_backups = f.inst.join(r"dxmod\backups\tools");
    let old_list = fs::read_dir(&tools_backups)
        .unwrap()
        .flatten()
        .map(|e| e.path().join("PreviousOutput.txt"))
        .find(|p| p.is_file())
        .expect("PreviousOutput.txt backed up");
    assert!(read(&old_list).contains(&*f.data.join(HORSE).display().to_string()));
    let list = read(&out.join(r"Pandora_Engine\PreviousOutput.txt"));
    assert!(list.lines().all(|l| l.starts_with(&*out.display().to_string())), "{list}");
    // The files Pandora may write that live in other mods were copied first.
    let copy = fs::read_dir(&tools_backups)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("pandora-"))
        .expect("pre-run copy");
    assert_eq!(read(&copy.join("Horsepower").join(HORSE)), "horsepower original");
    assert!(copy.join(crate::tools::guard::BACKUP_MANIFEST).is_file());
    // A second run: nothing left to move or point, still nothing in other mods.
    let r = core.run_tool("pandora").unwrap();
    assert!(r.changed_in_other_mods.is_empty() && !r.message.contains("переведён"), "{r:?}");
    assert!(!r.message.contains("В собственных настройках"), "said once: {}", r.message);
    assert_eq!(read(&f.mods.join("Horsepower").join(HORSE)), "horsepower original");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// What MO2 does silently, DXMod reports: a tool that rewrites an existing file of another mod
/// through the VFS (xEdit writing into it), with the pre-run copy of a known generator. Pandora
/// without an output mod writes into the REAL overwrite folder (no in-place rewrite of the horse,
/// no deletion through its old list); a write it still makes through the VFS is reported with the
/// copy from before the run.
#[test]
fn the_guard_reports_files_rewritten_inside_other_mods() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let pre = scratch("tools-guard-report");
    let report = pre.join("pandora.txt");
    let f = pandora_instance("tools-guard", &format!("--out {} --pandora-sim {}", q(&report), HORSE));
    // xEdit also writes over Horsepower's file in the virtual Data; Pandora writes over Precision
    // Creatures' vampire lord through the virtual Data before its build.
    let ini = f.inst.join("ModOrganizer.ini");
    let text = read(&ini);
    assert_eq!(text.matches(" made\r\n1\\binary").count(), 1);
    let text = text.replace(" made\r\n1\\binary", &format!(" made --create {} rewritten\r\n1\\binary", qs(&q(&f.data.join(HORSE)))));
    let sim = qs(&format!("--pandora-sim {HORSE}"));
    assert_eq!(text.matches(&sim).count(), 1);
    let text = text.replace(&sim, &qs(&format!("--create {} through-the-vfs --pandora-sim {HORSE}", q(&f.data.join(VAMP)))));
    write(&ini, text);
    // Pandora without an output mod: its old list and its patch selection are in the virtual Data
    // (here in «Pandora_Output OSTIM», which is not chosen as the output).
    backdate(&f.base);
    let (core, _log) = tools_core(&f);
    core.set_tool_output_mod("xedit", Some("xEdit Output")).unwrap();
    let r = core.run_tool("xedit").unwrap();
    assert_eq!(r.exit_code, Some(0));
    let want = vec![crate::tools::ChangedFile { r#mod: "Horsepower".into(), file: HORSE.into() }];
    assert_eq!(r.changed_in_other_mods, want, "{r:?}");
    assert_eq!(read(&f.mods.join("Horsepower").join(HORSE)), "rewritten", "usvfs wrote into the other mod");
    assert!(
        r.message.ends_with(
            "Внимание: за время работы SSEEdit изменился 1 файл в других модах: Horsepower (1). \
             Копии их прежнего вида у DXMod нет. Полный список — в dxmod.log."
        ),
        "{}",
        r.message
    );
    let json = serde_json::to_value(&r).unwrap();
    assert_eq!(json["changedInOtherMods"], serde_json::json!([{ "mod": "Horsepower", "file": HORSE }]));
    let dxlog = read(&f.base.join(r"dxmod-data\logs\dxmod.log"));
    assert!(dxlog.contains(&format!("changed outside its output: Horsepower \\ {HORSE}")), "full list in the log");
    // «Машина времени»: the run's event names the file.
    let tl = core
        .list_timeline(&crate::api::TimelineQuery { limit: 50, before: None })
        .unwrap();
    let ev = tl.iter().find(|e| e.title == "Инструмент: SSEEdit").expect("tool event");
    assert!(ev.detail.as_deref().is_some_and(|d| d.contains(&format!("• Horsepower: {HORSE}"))), "{ev:?}");

    // Pandora without an output mod: its own setting goes from the virtual Data to the REAL
    // overwrite folder; the horse is written there, not into Horsepower; the old list in
    // «Pandora_Output OSTIM» is not its list any more, so nothing is deleted; its patch selection
    // is brought along from there. The one write it still makes through the VFS is reported.
    write(&f.mods.join("Horsepower").join(HORSE), "horsepower original");
    backdate(&f.mods.join("Horsepower"));
    let ow = f.inst.join("overwrite");
    let r = core.run_tool("pandora").unwrap();
    assert_eq!(r.output_mod, None);
    assert_eq!(probe_values(&report, "PSIM_OUT"), [ow.display().to_string()]);
    assert_eq!(read(&f.mods.join("Horsepower").join(HORSE)), "horsepower original", "not rewritten in place");
    assert_eq!(read(&ow.join(HORSE)), format!("pandora-sim {HORSE}"));
    assert_eq!(read(&f.mods.join("Pandora_Output OSTIM").join(MASTER)), "previous pandora output", "not deleted");
    assert!(probe_values(&report, "PSIM_DELETED").is_empty());
    assert!(probe_values(&report, "PSIM_ACTIVE")[0].contains("tkds"), "the selection was brought along");
    assert!(read(&ow.join(r"Pandora_Engine\ActiveMods.json")).contains("tkds"));
    assert!(
        r.message.contains(&format!("папка вывода теперь {} (было: {})", ow.display(), f.data.display())),
        "{}",
        r.message
    );
    assert!(r.message.contains("скопирован в папку вывода overwrite из"), "{}", r.message);
    let mods: Vec<(&str, &str)> = r.changed_in_other_mods.iter().map(|c| (c.r#mod.as_str(), c.file.as_str())).collect();
    assert_eq!(mods, [("Precision Creatures", VAMP)], "{r:?}");
    assert_eq!(read(&f.mods.join("Precision Creatures").join(VAMP)), "through-the-vfs");
    let copy = fs::read_dir(f.inst.join(r"dxmod\backups\tools"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("pandora-"))
        .expect("pre-run copy");
    assert_eq!(read(&copy.join("Precision Creatures").join(VAMP)), "precision original");
    assert_eq!(read(&copy.join("Horsepower").join(HORSE)), "horsepower original");
    assert!(
        r.message.contains(&format!(
            "Внимание: за время работы Pandora Behaviour Engine+ изменился 1 файл в других модах: Precision Creatures (1). \
             Их копия до запуска — в {}.",
            copy.display()
        )),
        "{}",
        r.message
    );
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// `runTool(id, unattended)`: Pandora gets its own auto-run switches; a run counts only when it
/// exited with 0, wrote its output and its Engine.log lists built patches. Tools without such
/// switches are refused.
#[test]
fn an_unattended_pandora_run_must_finish_its_build() {
    use crate::tools::run::RunOptions;
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let pre = scratch("tools-unattended-report");
    let (report, log_file, exit_file) = (pre.join("pandora.txt"), pre.join("log.txt"), pre.join("exit.txt"));
    let files_file = pre.join("files.txt");
    let f = pandora_instance(
        "tools-unattended",
        &format!(
            "--out {} --pandora-log-file {} --pandora-files-file {} --pandora-sim {} --exit-from {} -ac",
            q(&report),
            q(&log_file),
            q(&files_file),
            sim_files(),
            q(&exit_file)
        ),
    );
    // A mod ABOVE the output mod has a file Pandora builds: in the game it would win.
    let modlist = f.profile.join("modlist.txt");
    let text = read(&modlist);
    let first = text.lines().position(|l| !l.starts_with('#')).unwrap();
    let mut lines: Vec<&str> = text.lines().collect();
    lines.insert(first, "+TK Dodge RE");
    write(&modlist, lines.join("\r\n") + "\r\n");
    write(&f.mods.join("TK Dodge RE").join(MASTER), "tk dodge behavior");
    backdate(&f.base);
    let (core, _log) = tools_core(&f);
    core.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    let un = RunOptions { unattended: true, cli: None };
    let r = core.run_tool_with("pandora", un.clone()).unwrap();
    assert_eq!(r.exit_code, Some(0));
    assert!(r.changed_files + r.new_files > 0);
    assert!(
        r.message.contains(
            "Внимание: мод вывода «Pandora_Output OSTIM» стоит в списке ниже, чем TK Dodge RE (1): у них есть файлы, \
             которые собирает Pandora, и в игре победят они, а не её новый вывод. Поднимите «Pandora_Output OSTIM» выше них."
        ),
        "{}",
        r.message
    );
    let text = read(&report);
    assert!(text.contains("UNKNOWN\t--auto_run"), "the switch was added:\n{text}");
    assert!(!text.contains("UNKNOWN\t--auto_close"), "-ac was there already, no second one:\n{text}");
    assert!(text.contains("UNKNOWN\t-ac"));
    // A build that wrote no file: only its log and an empty list. Not a build, even with a log
    // that lists patches.
    write(&files_file, "");
    let e = core.run_tool_with("pandora", un.clone()).unwrap_err();
    assert!(
        e.0.starts_with("Запуск без участия не удался: Pandora не записала новый непустой список собранных файлов"),
        "{e}"
    );
    let _ = fs::remove_file(&files_file);
    // No active patch in the selection: no «Pandora Mod» line is needed, files and list are.
    let out = f.mods.join("Pandora_Output OSTIM");
    write(&out.join(r"Pandora_Engine\ActiveMods.json"), ACTIVE.replace("true", "false"));
    write(&log_file, "INFO : Skyrim Patcher sim\r\n");
    core.run_tool_with("pandora", un.clone()).unwrap();
    write(&out.join(r"Pandora_Engine\ActiveMods.json"), ACTIVE);
    // A build that did not finish: exit code 0 (Pandora's Main is void), but no patch list.
    write(&log_file, "INFO : Skyrim Patcher sim\r\nWARN : something\r\n");
    let e = core.run_tool_with("pandora", un.clone()).unwrap_err();
    assert!(e.0.starts_with("Запуск без участия не удался: в Engine.log нет списка собранных патчей"), "{e}");
    write(&log_file, "INFO : Pandora Mod 1 : Sim - v.1\r\nFATAL : Export > defaultmale~0_master > FAILED > x\r\n");
    let e = core.run_tool_with("pandora", un.clone()).unwrap_err();
    assert!(e.0.contains("критическая ошибка: «FATAL : Export > defaultmale~0_master"), "{e}");
    // A non-zero exit.
    let _ = fs::remove_file(&log_file);
    write(&exit_file, "3");
    let e = core.run_tool_with("pandora", un.clone()).unwrap_err();
    assert!(e.0.starts_with("Запуск без участия не удался: Pandora Behaviour Engine+ завершился с кодом 3"), "{e}");
    // The normal button run stays as it was: no switches, a code 3 is reported, not refused.
    let r = core.run_tool("pandora").unwrap();
    assert_eq!(r.exit_code, Some(3));
    assert!(!read(&report).contains("--auto_run"));
    // Tools without auto-run switches.
    let e = core.run_tool_with("xedit", un.clone()).unwrap_err();
    assert!(e.0.contains("не умеет работать без участия"), "{e}");
    let last = tool(&core.list_tools().unwrap(), "pandora").last_run.clone().unwrap();
    assert_eq!(last.exit_code, Some(3));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// Pandora's own setting is one file for every profile, while MO2 keeps the output mod per
/// profile (`custom_overwrites`). Like the owner's build: profile «Lore» has «Pandora_Output» on
/// and «Pandora_Output OSTIM» off. DXMod follows the active profile, never writes into the other
/// profile's output, never turns an output mod on by itself, and takes the patch selection from
/// the active profile's mods.
#[test]
fn the_pandora_output_follows_the_active_profile() {
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let pre = scratch("tools-profiles-report");
    let report = pre.join("pandora.txt");
    let f = pandora_instance("tools-profiles", &format!("--out {} --pandora-sim {}", q(&report), sim_files()));
    let (ostim, lore_out, ow) = (f.mods.join("Pandora_Output OSTIM"), f.mods.join("Pandora_Output"), f.inst.join("overwrite"));
    write(&lore_out.join(r"Pandora_Engine\ActiveMods.json"), ACTIVE.replace("tkds", "lore"));
    let lore = f.inst.join(r"profiles\Lore");
    for e in fs::read_dir(&f.profile).unwrap().flatten().filter(|e| e.path().is_file()) {
        let mut data = fs::read(e.path()).unwrap();
        if e.file_name() == "modlist.txt" {
            let t = String::from_utf8(data).unwrap();
            data = t
                .replace("+Pandora_Output OSTIM\r\n", "-Pandora_Output OSTIM\r\n")
                .replace("-Pandora_Output\r\n", "+Pandora_Output\r\n")
                .into_bytes();
        }
        write(&lore.join(e.file_name()), data);
    }
    backdate(&f.base);
    let settings_json = f.mods.join(r"Pandora Behaviour Engine v4.4.0-beta\Settings.json");
    let output_path = || -> String {
        let v: serde_json::Value = serde_json::from_str(&read(&settings_json)).unwrap();
        v["games"]["SkyrimSE"]["outputPath"].as_str().unwrap().to_string()
    };
    let (core, _log) = tools_core(&f);
    // Default: «Pandora_Output OSTIM».
    core.set_tool_output_mod("pandora", Some("Pandora_Output OSTIM")).unwrap();
    assert_eq!(core.run_tool("pandora").unwrap().output_mod.as_deref(), Some("Pandora_Output OSTIM"));
    assert_eq!(output_path(), ostim.display().to_string());
    // Lore: Pandora's setting names OSTIM, which is off here (another profile's output): not used,
    // not turned on; the run goes to overwrite with Lore's patch selection.
    core.set_active_profile("Lore").unwrap();
    core.tools_changed();
    let p = tool(&core.list_tools().unwrap(), "pandora").clone();
    assert_eq!(p.output_mod, None, "{p:?}");
    assert!(p.problems.iter().any(|x| x.contains("«Pandora_Output OSTIM»") && x.contains("вывод другого профиля")), "{:?}", p.problems);
    assert_eq!(p.suggested_output_mod.as_deref(), Some("Pandora_Output"), "the enabled one of this profile");
    let problem = p.problems.iter().find(|x| x.contains("вывод другого профиля")).unwrap();
    assert!(
        problem.contains("он выключен (это вывод другого профиля): DXMod его не включает и запустит программу с выводом в overwrite;"),
        "single spaces where the lines join: {problem}"
    );
    assert!(p.problems.iter().all(|x| !x.contains("  ")), "{:?}", p.problems);
    let ostim_before = tree(&ostim);
    let r = core.run_tool("pandora").unwrap();
    assert_eq!(r.output_mod, None);
    assert_eq!(probe_values(&report, "PSIM_OUT"), [ow.display().to_string()]);
    assert!(probe_values(&report, "PSIM_ACTIVE")[0].contains("lore"), "Lore's selection, not OSTIM's");
    assert!(r.message.contains(&format!("(было: {})", ostim.display())), "{}", r.message);
    assert!(!r.message.contains("  "), "{}", r.message);
    assert_eq!(tree(&ostim), ostim_before, "the other profile's output is untouched");
    assert!(read(&lore.join("modlist.txt")).contains("-Pandora_Output OSTIM\r\n"), "never turned on");
    // MO2's own entry naming the switched-off mod: the run is refused, nothing is turned on.
    core.write_custom_overwrite("Pandora Behaviour Engine+", Some("Pandora_Output OSTIM")).unwrap();
    core.tools_changed();
    let e = core.run_tool("pandora").unwrap_err();
    assert!(e.0.contains("мод вывода «Pandora_Output OSTIM» выключен в этом профиле"), "{e}");
    assert!(read(&lore.join("modlist.txt")).contains("-Pandora_Output OSTIM\r\n"));
    assert_eq!(tree(&ostim), ostim_before);
    // Lore's own choice: «Pandora_Output».
    core.set_tool_output_mod("pandora", Some("Pandora_Output")).unwrap();
    let r = core.run_tool("pandora").unwrap();
    assert_eq!(r.output_mod.as_deref(), Some("Pandora_Output"));
    assert_eq!(probe_values(&report, "PSIM_OUT"), [lore_out.display().to_string()]);
    assert_eq!(tree(&ostim), ostim_before);
    // Back to Default: OSTIM again (its profile's choice), said in the message.
    core.set_active_profile("Default").unwrap();
    core.tools_changed();
    let lore_before = tree(&lore_out);
    let r = core.run_tool("pandora").unwrap();
    assert_eq!(r.output_mod.as_deref(), Some("Pandora_Output OSTIM"));
    assert_eq!(output_path(), ostim.display().to_string());
    assert!(r.message.contains(&format!("(было: {})", lore_out.display())), "{}", r.message);
    assert_eq!(tree(&lore_out), lore_before, "Lore's output is untouched");
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

/// The conflict index's origins rise with priority the way the VFS maps them (game Data, the mods
/// from the bottom of `modlist.txt` to its top line, overwrite last), so a larger position wins:
/// what `output_priority_note` relies on. Checked against the index's own winner and against what
/// a program sees through the real VFS.
#[test]
fn origins_rise_with_priority_like_the_vfs() {
    use crate::tools::run::output_priority_note;
    use doryx_core::OriginKind;
    let _g = lock(&PROCESS_TESTS);
    let mo2 = doryx_vfs::pids_by_name("ModOrganizer.exe");
    assert!(mo2.is_empty(), "ModOrganizer.exe is running ({mo2:?}); close it before this test");
    let pre = scratch("tools-origins-report");
    let report = pre.join("pandora.txt");
    let f = pandora_instance("tools-origins", "");
    // TK Dodge RE on the top line of the list, with the master behaviour the output mod has too;
    // overwrite with the vampire lord Precision Creatures has too.
    let modlist = f.profile.join("modlist.txt");
    let text = read(&modlist);
    let first = text.lines().position(|l| !l.starts_with('#')).unwrap();
    let mut lines: Vec<&str> = text.lines().collect();
    lines.insert(first, "+TK Dodge RE");
    write(&modlist, lines.join("\r\n") + "\r\n");
    write(&f.mods.join("TK Dodge RE").join(MASTER), "tk dodge behavior");
    write(&f.inst.join("overwrite").join(VAMP), "overwrite vampire");
    // Pandora (a probe) reads both files through the VFS.
    let ini = f.inst.join("ModOrganizer.ini");
    let args = format!("--out {} --read {} --read {}", q(&report), q(&f.data.join(MASTER)), q(&f.data.join(VAMP)));
    write(&ini, read(&ini).replace("5\\arguments=\r\n", &format!("5\\arguments={}\r\n", qs(&args))));
    backdate(&f.base);
    let (core, _log) = tools_core(&f);
    let index = core
        .with_session(|s| Ok(doryx_core::ConflictIndex::for_profile(&s.instance, &s.profile)))
        .unwrap();
    let origins = index.origins();
    let pos = |name: &str| origins.iter().position(|o| o.name == name).unwrap_or_else(|| panic!("{name}"));
    assert_eq!(origins[0].kind, OriginKind::GameData);
    assert_eq!(origins.last().unwrap().kind, OriginKind::Overwrite);
    // modlist.txt, top to bottom: TK Dodge RE, Synthesis_Output, Pandora_Output OSTIM, … Horsepower,
    // Precision Creatures.
    let order = ["Precision Creatures", "Horsepower", "Pandora_Output OSTIM", "Synthesis_Output", "TK Dodge RE"];
    for w in order.windows(2) {
        assert!(pos(w[0]) < pos(w[1]), "{} must be below {}", w[0], w[1]);
    }
    assert!(pos("TK Dodge RE") < origins.len() - 1, "overwrite above every mod");
    assert_eq!(index.who_provides(MASTER).unwrap().winner_name, "TK Dodge RE");
    assert_eq!(index.winner(VAMP), Some((origins.len() - 1) as u32), "overwrite wins");
    // The same winners through the real VFS.
    core.run_tool("pandora").unwrap();
    assert_eq!(probe_value(&report, "READ", &f.data.join(MASTER).display().to_string()).as_deref(), Some("tk dodge behavior"));
    assert_eq!(probe_value(&report, "READ", &f.data.join(VAMP).display().to_string()).as_deref(), Some("overwrite vampire"));
    // So the warning names what is above the output mod, and nothing below it.
    let out = f.mods.join("Pandora_Output OSTIM");
    let rels = [MASTER.to_string(), VAMP.to_string(), HORSE.to_string()];
    let note = output_priority_note(&index, "Pandora_Output OSTIM", &out, &rels).unwrap();
    assert!(note.contains("стоит в списке ниже, чем TK Dodge RE (1), overwrite (1):"), "{note}");
    assert!(!note.contains("Horsepower") && !note.contains("Precision"), "{note}");
    assert_eq!(output_priority_note(&index, "TK Dodge RE", &f.mods.join("TK Dodge RE"), &rels[..1]), None);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
    let _ = fs::remove_dir_all(&pre);
}

fn release_json(base: &str, tag: &str, assets: &[(&str, usize)]) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "tag_name": tag,
        "html_url": format!("{base}/release/{tag}"),
        "assets": assets.iter().map(|(n, size)| serde_json::json!({
            "name": n, "size": size, "browser_download_url": format!("{base}/dl/{n}")
        })).collect::<Vec<_>>()
    }))
    .unwrap()
}

#[test]
fn install_from_github_as_a_tool_and_as_a_mod() {
    let f = tools_instance("tools-install-gh");
    let (core, log) = tools_core(&f);
    let server = Mini::start();
    lock(&core.tools.net).github_api = server.base.clone();
    let probe = fs::read(probe_exe()).unwrap();
    // xEdit: a zip served under the release's .7z name (DXMod reads the format from the bytes).
    let xe = zip_of(&[("xEdit64.exe", &probe), ("Edit Scripts/x.pas", b"script")]);
    server.put("/repos/TES5Edit/TES5Edit/releases/latest", release_json(&server.base, "xedit-4.1.6", &[("xEdit.4.1.6.7z", xe.len())]));
    server.put("/dl/xEdit.4.1.6.7z", xe.clone());
    // The version check (cached for a day): both xEdit entries see the newer release.
    assert!(core.refresh_latest(false, Some("github:TES5Edit/TES5Edit")));
    let list = core.list_tools().unwrap();
    for id in ["xedit", "xedit-autoclean"] {
        let t = tool(&list, id);
        assert_eq!((t.state, t.latest.as_deref()), ("update", Some("4.1.6")), "{t:?}");
        let d = t.download.as_ref().unwrap();
        assert_eq!(
            (d.site.as_str(), d.file_name.as_deref(), d.size_bytes, d.install_as.as_str(), d.premium_only),
            ("github", Some("xEdit.4.1.6.7z"), Some(xe.len() as u64), "tool", false)
        );
    }
    core.refresh_latest(false, None);
    assert_eq!(server.hits("/repos/TES5Edit/TES5Edit/releases/latest"), 1, "cached for a day");
    let spec = Registry::embedded().get("xedit").unwrap();
    let text = core.install_tool_now(spec).unwrap();
    assert!(text.contains("xEdit 4.1.6"), "{text}");
    let dir = f.tools.join("xEdit 4.1.6");
    assert!(dir.join("xEdit64.exe").is_file() && dir.join(r"Edit Scripts\x.pas").is_file());
    assert!(f.tools.join(r"SSEEdit 4.1.5f\SSEEdit64.exe").is_file(), "the old copy stays");
    let dl = f.inst.join(r"downloads\xEdit.4.1.6.7z");
    assert_eq!(fs::read(&dl).unwrap(), xe);
    let meta = fs::read_to_string(f.inst.join(r"downloads\xEdit.4.1.6.7z.meta")).unwrap();
    assert!(meta.contains("version=4.1.6") && meta.contains("installed=true"), "{meta}");
    let x = tool(&core.list_tools().unwrap(), "xedit").clone();
    assert_eq!((x.source, x.version.as_deref(), x.latest.as_deref()), (Some("dxmod"), Some("4.1.6"), Some("4.1.6")), "{x:?}");
    assert!(x.arguments.contains(" -sse -D:\""), "xEdit64.exe gets -sse: {}", x.arguments);
    assert_eq!(x.state, "ready");
    // The archive has no SSEEditQuickAutoClean.exe: Quick Auto Clean runs the new xEdit64.exe
    // with -qac (and -sse, as that exe name does not select the game).
    let q = tool(&core.list_tools().unwrap(), "xedit-autoclean").clone();
    assert_eq!((q.state, q.source, q.version.as_deref()), ("ready", Some("dxmod"), Some("4.1.6")), "{q:?}");
    assert!(q.path.as_deref().unwrap().ends_with(r"xEdit 4.1.6\xEdit64.exe"));
    assert!(q.arguments.starts_with("-qac -sse -D:\""), "{}", q.arguments);
    assert_eq!(q.executable_title.as_deref(), Some("SSEEditQuickAutoClean"));
    // The task ended done, and tools were announced.
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS
        && v.as_array().is_some_and(|a| a.iter().any(|t| t["id"] == "tool-install-xedit" && t["outcome"] == "done"))));
    // Again: the archive is reused, a new folder is made, nothing is overwritten.
    core.install_tool_now(spec).unwrap();
    assert_eq!(server.hits("/dl/xEdit.4.1.6.7z"), 1, "the download is reused");
    assert!(f.tools.join(r"xEdit 4.1.6 (2)\xEdit64.exe").is_file());

    // Pandora as a mod: the .NET 10 build is picked (the runtime is on this "PC"), the mod of
    // the tool is replaced through the installer.
    // The user's files in the live mod: Settings.json (also in the new archive, with other
    // content) and a patch of their own the new archive does not have.
    let live = f.mods.join("Pandora Behaviour Engine v4.4.0-beta");
    let user_settings = fs::read_to_string(live.join("Settings.json")).unwrap();
    write(&live.join(r"Nemesis_Engine\mod\mine\info.ini"), "my patch");
    // The archive it was installed from is still in the downloads: it tells the user's own files
    // (never in it) from the author's.
    write(&live.join("meta.ini"), "[General]\r\ninstallationFile=Pandora 4.4.0.zip\r\n");
    write(
        &f.inst.join(r"downloads\Pandora 4.4.0.zip"),
        zip_of(&[("Pandora Behaviour Engine+.exe", &probe), ("Pandora_Engine/Skyrim/old.txt", b"old")]),
    );
    let pa = zip_of(&[
        ("Pandora Behaviour Engine+.exe", b"new exe"),
        ("Pandora_Engine/Skyrim/t.txt", b"t"),
        ("Settings.json", b"{\"games\": {}}"),
    ]);
    let full = zip_of(&[("Pandora Behaviour Engine+.exe", b"full")]);
    server.put(
        "/repos/Monitor221hz/Pandora-Behaviour-Engine-Plus/releases/latest",
        release_json(
            &server.base,
            "v5.0.0-beta",
            &[("Pandora_Behaviour_Engine_v5.0.0-beta.zip", full.len()), ("Pandora_Behaviour_Engine_v5.0.0-beta_win-x64_net.zip", pa.len())],
        ),
    );
    server.put("/dl/Pandora_Behaviour_Engine_v5.0.0-beta_win-x64_net.zip", pa);
    server.put("/dl/Pandora_Behaviour_Engine_v5.0.0-beta.zip", full);
    let text = core.install_tool_now(Registry::embedded().get("pandora").unwrap()).unwrap();
    assert!(text.contains("обновлён в моде «Pandora Behaviour Engine v4.4.0-beta»"), "{text}");
    assert_eq!(server.hits("/dl/Pandora_Behaviour_Engine_v5.0.0-beta.zip"), 0);
    assert!(f.mods.join(r"Pandora Behaviour Engine v4.4.0-beta\Pandora_Engine\Skyrim\t.txt").is_file());
    assert_eq!(fs::read_to_string(live.join("Settings.json")).unwrap(), user_settings, "the user's settings win");
    assert_eq!(fs::read_to_string(live.join(r"Nemesis_Engine\mod\mine\info.ini")).unwrap(), "my patch");
    assert!(text.contains("Оставлены ваши файлы (2)") && text.contains("Settings.json"), "{text}");
    assert!(text.contains("сверено со старым архивом"), "{text}");
    assert!(text.contains("целиком сохранена"), "{text}");
    assert_eq!(fs::read(live.join("Pandora Behaviour Engine+.exe")).unwrap(), b"new exe", "the new exe is in place");
    let kept = [f.inst.join(r"dxmod\replaced"), f.mods.join(".dxmod-replaced")]
        .iter()
        .any(|d| fs::read_dir(d).is_ok_and(|mut r| r.next().is_some()));
    assert!(kept, "the old files of the mod are kept");
    let p = tool(&core.list_tools().unwrap(), "pandora").clone();
    assert_eq!(p.latest.as_deref(), Some("5.0.0-beta"));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

#[test]
fn install_from_nexus_premium_as_a_tool() {
    use doryx_nexus::mock::{MockConfig, MockFile, MockMod, MockServer};
    let f = tools_instance("tools-install-nexus");
    let (core, _log) = tools_core(&f);
    let server = MockServer::start(MockConfig::default());
    server.set(|c| c.premium = true);
    let probe = fs::read(probe_exe()).unwrap();
    server.add_mod(MockMod {
        mod_id: 68518,
        name: "DynDOLOD 3".into(),
        version: "3.00".into(),
        category_id: 39,
        author: "sheson".into(),
        summary: "LOD".into(),
    });
    server.add_file(MockFile {
        mod_id: 68518,
        file_id: 9001,
        name: "DynDOLOD 3.00".into(),
        file_name: "DynDOLOD 3.00-68518-3-00-Alpha-200.zip".into(),
        version: "3.00 Alpha 200".into(),
        category_id: 1,
        data: zip_of(&[("DynDOLOD/TexGenx64.exe", &probe), ("DynDOLOD/DynDOLODx64.exe", &probe)]),
    });
    let target = format!("{}-apptest-tools-{}", doryx_nexus::credentials::KEY_TARGET, std::process::id());
    core.nexus.use_test_server(&server.api_base, &target);
    core.set_nexus_api_key(&MockConfig::default().api_key).unwrap();
    let r = (|| {
        let text = core.install_tool_now(Registry::embedded().get("dyndolod").unwrap())?;
        Ok::<_, crate::error::AppError>(text)
    })();
    let _ = doryx_nexus::credentials::delete(&target);
    let text = r.unwrap();
    assert!(text.contains("TexGen") && text.contains("DynDOLOD"), "{text}");
    let dir = f.tools.join("DynDOLOD 3.00 Alpha 200");
    assert!(dir.join("DynDOLODx64.exe").is_file(), "single top folder unwrapped");
    let list = core.list_tools().unwrap();
    for id in ["texgen", "dyndolod"] {
        let t = tool(&list, id);
        assert_eq!(t.source, Some("dxmod"), "{t:?}");
        assert!(t.path.as_deref().unwrap().starts_with(&*dir.display().to_string()));
    }
    assert_eq!(tool(&list, "dyndolod").executable_title.as_deref(), Some("DynDOLODx64"), "the MO2 entry stays the title");
    assert!(doryx_nexus::meta::find_download(&f.inst.join("downloads"), 68518, 9001).is_some(), "MO2 .meta written");
    assert!(credentials_gone(&target));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

fn credentials_gone(target: &str) -> bool {
    doryx_nexus::credentials::load(target).map(|k| k.is_none()).unwrap_or(true)
}

fn sha512(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha512::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_portable_dotnet_sdk_installs_from_mocked_microsoft_files() {
    let f = tools_instance("tools-dotnet");
    let (core, _log) = tools_core(&f);
    let server = Mini::start();
    let base = server.base.clone();
    lock(&core.tools.net).dotnet_index = format!("{base}/releases-index.json");
    let sdk = zip_of(&[
        ("dotnet.exe", b"host 10"),
        ("sdk/10.0.404/dotnet.dll", b"sdk"),
        ("shared/Microsoft.NETCore.App/10.0.15/System.dll", b"rt10"),
    ]);
    let rt9 = zip_of(&[("dotnet.exe", b"host 9"), ("shared/Microsoft.NETCore.App/9.0.23/System.dll", b"rt9")]);
    let rt8 = zip_of(&[("dotnet.exe", b"host 8"), ("shared/Microsoft.NETCore.App/8.0.34/System.dll", b"rt8")]);
    let files = |kind: &str, ver: &str, data: &[u8], hash: Option<&str>| {
        serde_json::json!([{
            "name": format!("dotnet-{kind}-win-x64.zip"), "rid": "win-x64",
            "url": format!("{base}/z/dotnet-{kind}-{ver}-win-x64.zip"),
            "hash": hash.map(str::to_string).unwrap_or_else(|| sha512(data)), "size": data.len()
        }])
    };
    let channel = |sdk_v: &str, rt_v: &str, sdk_files: Value, rt_files: Value| {
        serde_json::to_vec(&serde_json::json!({"releases": [
            {"release-version": rt_v, "sdk": {"version": sdk_v, "files": sdk_files}, "runtime": {"version": rt_v, "files": rt_files}}
        ]}))
        .unwrap()
    };
    let index = serde_json::json!({"releases-index": [
        {"channel-version": "11.0", "latest-sdk": "11.0.100", "latest-runtime": "11.0.0", "release-type": "sts", "support-phase": "active", "releases.json": format!("{base}/11.0.json")},
        {"channel-version": "10.0", "latest-sdk": "10.0.404", "latest-runtime": "10.0.15", "release-type": "lts", "support-phase": "active", "releases.json": format!("{base}/10.0.json")},
        {"channel-version": "9.0", "latest-sdk": "9.0.321", "latest-runtime": "9.0.23", "release-type": "sts", "support-phase": "eol", "releases.json": format!("{base}/9.0.json")},
        {"channel-version": "8.0", "latest-sdk": "8.0.428", "latest-runtime": "8.0.34", "release-type": "lts", "support-phase": "eol", "releases.json": format!("{base}/8.0.json")}
    ]});
    server.put("/releases-index.json", serde_json::to_vec(&index).unwrap());
    // First a corrupted SDK zip: refused, nothing installed.
    server.put("/10.0.json", channel("10.0.404", "10.0.15", files("sdk", "10.0.404", &sdk, Some("00")), Value::Null));
    server.put("/9.0.json", channel("9.0.321", "9.0.23", Value::Null, files("runtime", "9.0.23", &rt9, None)));
    server.put("/8.0.json", channel("8.0.428", "8.0.34", Value::Null, files("runtime", "8.0.34", &rt8, None)));
    server.put("/z/dotnet-sdk-10.0.404-win-x64.zip", sdk.clone());
    server.put("/z/dotnet-runtime-9.0.23-win-x64.zip", rt9);
    server.put("/z/dotnet-runtime-8.0.34-win-x64.zip", rt8);
    let e = core.install_dotnet_now(&f.tools).unwrap_err();
    assert!(e.0.contains("SHA-512"), "{e}");
    let root = f.tools.join("dotnet");
    assert!(!root.join("sdk").exists(), "nothing unpacked from a bad zip");
    // The real files.
    server.put("/10.0.json", channel("10.0.404", "10.0.15", files("sdk", "10.0.404", &sdk, None), Value::Null));
    let text = core.install_dotnet_now(&f.tools).unwrap();
    assert!(text.contains("10.0.404") && text.contains("9.0.23") && text.contains("8.0.34"), "{text}");
    assert!(root.join(r"sdk\10.0.404\dotnet.dll").is_file());
    for v in ["10.0.15", "9.0.23", "8.0.34"] {
        assert!(root.join(format!(r"shared\Microsoft.NETCore.App\{v}\System.dll")).is_file(), "{v}");
    }
    assert_eq!(fs::read(root.join("dotnet.exe")).unwrap(), b"host 8", "files of later zips replace earlier ones");
    assert!(!root.join(".download").exists(), "the zips are removed");
    assert_eq!(server.hits("/11.0.json"), 0, "the STS channel is not read");
    // Synthesis no longer needs setup; a second install has nothing to do.
    let s = tool(&core.list_tools().unwrap(), "synthesis").clone();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    assert!(core.install_dotnet_now(&f.tools).unwrap().contains("уже установлен"));
    assert!(states(&core.list_tools().unwrap()).iter().any(|(id, st)| id == "synthesis" && *st == "ready"));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn downloads_are_reused_only_when_size_and_hash_match() {
    let f = tools_instance("tools-hash");
    let (core, _log) = tools_core(&f);
    let server = Mini::start();
    lock(&core.tools.net).github_api = server.base.clone();
    let probe = fs::read(probe_exe()).unwrap();
    let xe = zip_of(&[("xEdit64.exe", &probe)]);
    let release = |digest: &str| {
        serde_json::to_vec(&serde_json::json!({
            "tag_name": "xedit-4.1.6",
            "html_url": format!("{}/release", server.base),
            "assets": [{"name": "xEdit.4.1.6.7z", "size": xe.len(), "digest": format!("sha256:{digest}"),
                        "browser_download_url": format!("{}/dl/xEdit.4.1.6.7z", server.base)}]
        }))
        .unwrap()
    };
    server.put("/repos/TES5Edit/TES5Edit/releases/latest", release(&sha256_hex(&xe).to_uppercase()));
    server.put("/dl/xEdit.4.1.6.7z", xe.clone());
    // Same size, other bytes: not the release asset, so it is downloaded again (and kept).
    let other = vec![0u8; xe.len()];
    write(&f.inst.join(r"downloads\xEdit.4.1.6.7z"), &other);
    let spec = Registry::embedded().get("xedit").unwrap();
    core.install_tool_now(spec).unwrap();
    assert_eq!(server.hits("/dl/xEdit.4.1.6.7z"), 1);
    assert_eq!(fs::read(f.inst.join(r"downloads\xEdit.4.1.6 (2).7z")).unwrap(), xe);
    assert_eq!(fs::read(f.inst.join(r"downloads\xEdit.4.1.6.7z")).unwrap(), other, "never overwritten");
    // The name is still taken by the other file: the next install downloads again, as (3).
    core.install_tool_now(spec).unwrap();
    assert_eq!(server.hits("/dl/xEdit.4.1.6.7z"), 2);
    assert!(f.inst.join(r"downloads\xEdit.4.1.6 (3).7z").is_file());
    // A download whose hash does not match GitHub's digest is refused and removed.
    server.put("/repos/TES5Edit/TES5Edit/releases/latest", release(&"0".repeat(64)));
    assert!(core.refresh_latest(true, Some("github:TES5Edit/TES5Edit")));
    let before: Vec<_> = fs::read_dir(f.inst.join("downloads")).unwrap().flatten().map(|e| e.file_name()).collect();
    let e = core.install_tool_now(spec).unwrap_err();
    assert!(e.0.contains("SHA-256"), "{e}");
    let after: Vec<_> = fs::read_dir(f.inst.join("downloads")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(before.len(), after.len(), "the bad download left nothing behind: {after:?}");
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

#[test]
fn a_free_accounts_wait_for_the_nxm_link_can_be_cancelled() {
    use doryx_nexus::mock::{MockConfig, MockFile, MockMod, MockServer};
    let f = tools_instance("tools-nxm-cancel");
    let (core, log) = tools_core(&f);
    let server = MockServer::start(MockConfig::default()); // a free account
    server.add_mod(MockMod {
        mod_id: 68518,
        name: "DynDOLOD 3".into(),
        version: "3.00".into(),
        category_id: 39,
        author: "sheson".into(),
        summary: "LOD".into(),
    });
    server.add_file(MockFile {
        mod_id: 68518,
        file_id: 9001,
        name: "DynDOLOD 3.00".into(),
        file_name: "DynDOLOD 3.00-68518.zip".into(),
        version: "3.00 Alpha 200".into(),
        category_id: 1,
        data: zip_of(&[("DynDOLOD/DynDOLODx64.exe", b"x")]),
    });
    let target = format!("{}-apptest-tools-free-{}", doryx_nexus::credentials::KEY_TARGET, std::process::id());
    core.nexus.use_test_server(&server.api_base, &target);
    core.set_nexus_api_key(&MockConfig::default().api_key).unwrap();
    let c2 = core.clone();
    let h = std::thread::spawn(move || c2.install_tool_now(Registry::embedded().get("dyndolod").unwrap()));
    let waiting = || {
        lock(&log).iter().any(|(n, v)| {
            n == EV_TASKS
                && v.as_array().is_some_and(|a| {
                    a.iter().any(|t| t["id"] == "tool-install-dyndolod" && t["detail"].as_str().is_some_and(|d| d.contains("Mod Manager Download")))
                })
        })
    };
    let start = Instant::now();
    while !waiting() {
        assert!(start.elapsed() < Duration::from_secs(30), "no wait for the link");
        std::thread::sleep(Duration::from_millis(50));
    }
    core.cancel_install();
    let r = h.join().unwrap();
    let _ = doryx_nexus::credentials::delete(&target);
    let e = r.unwrap_err();
    assert!(e.0.contains("Установка отменена"), "{e}");
    assert!(lock(&log).iter().any(|(n, v)| n == EV_TASKS
        && v.as_array().is_some_and(|a| a.iter().any(|t| t["id"] == "tool-install-dyndolod" && t["outcome"] == "cancelled"))));
    assert!(credentials_gone(&target));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

#[test]
fn the_dotnet_sdk_plan_names_versions_sizes_and_what_lands_on_c() {
    let f = tools_instance("tools-dotnet-plan");
    let (core, _log) = tools_core(&f);
    let server = Mini::start();
    let base = server.base.clone();
    lock(&core.tools.net).dotnet_index = format!("{base}/releases-index.json");
    let zips = [("sdk", "10.0.404", 3000usize), ("runtime", "9.0.23", 200), ("runtime", "8.0.34", 100)];
    for (kind, v, size) in zips {
        server.put(&format!("/z/dotnet-{kind}-{v}-win-x64.zip"), vec![7u8; size]);
    }
    let file = |kind: &str, v: &str| serde_json::json!([{"name": format!("dotnet-{kind}-win-x64.zip"), "rid": "win-x64",
        "url": format!("{base}/z/dotnet-{kind}-{v}-win-x64.zip"), "hash": "ab"}]);
    let channel = |sdk: &str, rt: &str| serde_json::to_vec(&serde_json::json!({"releases": [
        {"sdk": {"version": sdk, "files": file("sdk", sdk)}, "runtime": {"version": rt, "files": file("runtime", rt)}}]})).unwrap();
    server.put("/releases-index.json", serde_json::to_vec(&serde_json::json!({"releases-index": [
        {"channel-version": "10.0", "latest-sdk": "10.0.404", "latest-runtime": "10.0.15", "release-type": "lts", "support-phase": "active", "releases.json": format!("{base}/10.0.json")},
        {"channel-version": "9.0", "latest-sdk": "9.0.321", "latest-runtime": "9.0.23", "release-type": "sts", "support-phase": "eol", "releases.json": format!("{base}/9.0.json")},
        {"channel-version": "8.0", "latest-sdk": "8.0.428", "latest-runtime": "8.0.34", "release-type": "lts", "support-phase": "eol", "releases.json": format!("{base}/8.0.json")}
    ]})).unwrap());
    server.put("/10.0.json", channel("10.0.404", "10.0.15"));
    server.put("/9.0.json", channel("9.0.321", "9.0.23"));
    server.put("/8.0.json", channel("8.0.428", "8.0.34"));
    let plan = core.get_dotnet_sdk_plan().unwrap();
    assert!(!plan.installed);
    assert_eq!(plan.sdk_version.as_deref(), Some("10.0.404"));
    assert_eq!(plan.runtimes, ["9.0.23", "8.0.34"]);
    assert_eq!(plan.total_bytes, Some(3300), "sizes from HEAD requests");
    assert_eq!(plan.folder, f.tools.join("dotnet").display().to_string());
    assert_eq!(plan.min_sdk, "5");
    assert!(plan.touches_c.iter().any(|l| l.contains("NuGet.Config")), "{:?}", plan.touches_c);
    assert_eq!(server.hits("HEAD /z/dotnet-sdk-10.0.404-win-x64.zip"), 1);
    assert_eq!(server.hits("/z/dotnet-sdk-10.0.404-win-x64.zip"), 0, "nothing downloaded");
    let json = serde_json::to_value(&plan).unwrap();
    for k in ["installed", "sdkVersion", "runtimes", "totalBytes", "folder", "minSdk", "touchesC"] {
        assert!(json.get(k).is_some(), "contract field {k}");
    }
    // Cached for a day.
    core.get_dotnet_sdk_plan().unwrap();
    assert_eq!(server.hits("/releases-index.json"), 1);
    // A system SDK counts as installed.
    fs::create_dir_all(f.sysdotnet.join(r"sdk\10.0.100")).unwrap();
    let plan = core.get_dotnet_sdk_plan().unwrap();
    assert!(plan.installed);
    assert_eq!((plan.sdk_version.as_deref(), plan.total_bytes), (Some("10.0.100"), None));
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

#[test]
fn synthesis_patchers_are_prepared_outside_the_vfs() {
    let f = tools_instance("tools-prepare");
    // For this test the Synthesis probe reports its environment and reads a file that exists
    // only in a mod: outside the VFS it is not there.
    let ini = f.inst.join("ModOrganizer.ini");
    let text = fs::read_to_string(&ini).unwrap();
    let swap = format!(
        "--env NUGET_PACKAGES --env TEMP --env APPDATA --env LOCALAPPDATA --env NUGET_HTTP_CACHE_PATH --read {} --stat ",
        qs(&format!("\"{}\"", f.data.join(r"textures\a.txt").display()))
    );
    write(&ini, text.replace("--env NUGET_PACKAGES --create ", &swap));
    write(
        &f.tools.join(r"Synthesis\PipelineSettings.json"),
        r#"{"Version": 2, "BlockBuildingWithinMo2": true, "Shortcircuit": true, "DotNetPathOverride": "", "Profiles": [
  {"ID": "p1", "Nickname": "Skyrim", "TargetRelease": "SkyrimSE", "DataPathOverride": null, "Groups": [
    {"On": true, "Name": "Synthesis", "Patchers": [
      {"$type": "Synthesis.Bethesda.Execution.Settings.GithubPatcherSettings, Synthesis.Bethesda.Execution", "ID": "pat1", "Nickname": "SorcererPatcher", "On": true}]}]}]}"#,
    );
    write(&f.tools.join(r"Synthesis\GuiSettings.json"), r#"{"SelectedProfile": "p1"}"#);
    let (core, log) = tools_core(&f);
    let pipe = f.tools.join(r"Synthesis\PipelineSettings.json");
    let on = fs::read_to_string(&pipe).unwrap();
    let rep = f.out.join("synthesis.txt");
    // MO2 mode off (or absent: Synthesis's default is off) builds inside the VFS by itself:
    // nothing to prepare, and a normal Synthesis window is never opened outside the VFS.
    let absent = on.replace("\"BlockBuildingWithinMo2\": true, ", "");
    let off = on.replace("\"BlockBuildingWithinMo2\": true", "\"BlockBuildingWithinMo2\": false");
    for (text, what) in [(absent, "absent"), (off, "false"), ("{ broken".to_string(), "unreadable")] {
        write(&pipe, &text);
        core.tools_changed();
        let s = tool(&core.list_tools().unwrap(), "synthesis").clone();
        assert!(!s.needs_prepare, "{what}");
        assert!(!s.problems.iter().any(|p| p.contains("не собраны")), "{what}: {:?}", s.problems);
        let e = core.prepare_synthesis().unwrap_err();
        let expected = if what == "unreadable" { "не открывает" } else { "Подготовка патчеров не нужна" };
        assert!(e.0.contains(expected), "{what}: {e}");
        assert!(!rep.exists(), "{what}: Synthesis was not started");
        assert_eq!(fs::read_to_string(&pipe).unwrap(), text, "{what}: settings untouched");
    }
    write(&pipe, &on);
    core.tools_changed();
    // No SDK: a clear refusal.
    let e = core.prepare_synthesis().unwrap_err();
    assert!(e.0.contains(".NET SDK"), "{e}");
    let sdk = f.tools.join("dotnet");
    write(&sdk.join("dotnet.exe"), "host");
    fs::create_dir_all(sdk.join(r"sdk\10.0.404")).unwrap();
    core.tools_changed();
    let s = tool(&core.list_tools().unwrap(), "synthesis").clone();
    assert!(s.needs_prepare);
    assert!(
        s.problems.iter().any(|p| p.contains("не собраны (0 из 1") && p.contains("«Подготовить патчеры»")),
        "{:?}",
        s.problems
    );
    let r = core.prepare_synthesis().unwrap();
    assert_eq!(r.exit_code, Some(0));
    assert!(r.message.contains("собрано 0 из 1") && r.message.contains("SorcererPatcher"), "{}", r.message);
    assert!(r.message.contains("«Подготовить патчеры»"), "{}", r.message);
    assert_eq!(fs::read_to_string(&pipe).unwrap(), on, "the prep run does not point Synthesis at the real Data");
    let env = |k: &str| probe_value(&rep, "ENV", k).unwrap_or_default();
    assert_eq!(env("TEMP"), sdk.join("temp").display().to_string());
    assert_eq!(env("APPDATA"), sdk.join(r"home\AppData\Roaming").display().to_string());
    assert_eq!(env("LOCALAPPDATA"), sdk.join(r"home\AppData\Local").display().to_string());
    assert_eq!(env("NUGET_HTTP_CACHE_PATH"), sdk.join(r".nuget\v3-cache").display().to_string());
    assert_eq!(env("DOTNET_ROOT"), sdk.display().to_string());
    let text = fs::read_to_string(&rep).unwrap();
    assert!(text.contains("READ_ERR\t"), "not inside the VFS: the mod's file is not in Data:\n{text}");
    let st = game_states(&log);
    assert!(st.iter().any(|v| v["state"] == "running" && v["exe"] == "Synthesis (подготовка патчеров)"), "{st:?}");
    assert!(st.last().is_some_and(|v| v["state"] == "exited"));
    // What Synthesis leaves after a build: Build.meta in its working folder (DXMod's TEMP).
    let built = sdk.join(r"temp\Synthesis\p1\Git\pat1");
    write(&built.join(r"Runner\SorcererPatcher.dll"), "dll");
    write(
        &built.join("Build.meta"),
        serde_json::json!({"ExecutablePath": built.join(r"Runner\SorcererPatcher.dll")}).to_string(),
    );
    core.tools_changed();
    let s = tool(&core.list_tools().unwrap(), "synthesis").clone();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    assert!(!s.needs_prepare);
    let r = core.prepare_synthesis().unwrap();
    assert!(r.message.contains("все патчеры собраны вне VFS (1 из 1)"), "{}", r.message);
    assert!(!core.events.game().is_busy());
    drop(core);
    let _ = fs::remove_dir_all(&f.base);
}

/// Read-only detection on the owner's build: `cargo test -p doryx-app real_build_tools --
/// --ignored --nocapture`. Prints what `listTools` returns; asserts nothing in the build changed.
#[test]
#[ignore]
fn real_build_tools() {
    let real = PathBuf::from(r"D:\TrueAE\TRUEAE_V54_EXT");
    if !real.join("ModOrganizer.ini").is_file() {
        return;
    }
    let profile = real.join(r"profiles\V5.4 NO-LORE");
    let watch = [
        real.join("ModOrganizer.ini"),
        profile.join("settings.ini"),
        profile.join("modlist.txt"),
        real.join(r"mods\BodySlide and Outfit Studio\CalienteTools\BodySlide\Config.xml"),
        real.join(r"mods\Pandora Behaviour Engine v4.4.0-beta\Settings.json"),
        real.join(r"tools\Synthesis\PipelineSettings.json"),
    ];
    let before: Vec<Option<Vec<u8>>> = watch.iter().map(|p| fs::read(p).ok()).collect();
    let tools_json_before = real.join(r"dxmod\tools.json").exists();
    let data = scratch("tools-real");
    let (sink, _log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths {
                data_dir: data.join("dxmod-data"),
                usvfs_dir: PathBuf::new(),
                helper_exe: PathBuf::new(),
            },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    // Open without writing: the session is built directly (no settings of DXMod's real copy).
    let instance = Arc::new(doryx_core::Instance::open(&real).unwrap());
    let session = core.build_session(instance, "V5.4 NO-LORE").unwrap();
    *lock(&core.session) = Some(session);
    let started = Instant::now();
    let list = core.tool_infos(true).unwrap();
    println!("listTools on the real build in {} ms:", started.elapsed().as_millis());
    for t in &list {
        println!(
            "- {} [{}] v{} source={} title={:?}\n    path={:?}\n    args={}\n    output={:?} suggested={:?}\n    requires={:?}\n    problems={:?}",
            t.id,
            t.state,
            t.version.as_deref().unwrap_or("?"),
            t.source.unwrap_or("-"),
            t.executable_title,
            t.path,
            t.arguments,
            t.output_mod,
            t.suggested_output_mod,
            t.requires,
            t.problems
        );
    }
    let after: Vec<Option<Vec<u8>>> = watch.iter().map(|p| fs::read(p).ok()).collect();
    assert_eq!(before, after, "nothing in the real build changed");
    assert_eq!(real.join(r"dxmod\tools.json").exists(), tools_json_before);
    drop(core);
    let _ = fs::remove_dir_all(&data);
}

/// The guard's walk on the owner's build, read only: `cargo test -p doryx-app
/// real_build_guard_walk -- --ignored --nocapture`. Prints how long walking every enabled mod and
/// the game's Data takes, and what changed there in the last `DXMOD_GUARD_HOURS` hours (default 2).
#[test]
#[ignore]
fn real_build_guard_walk() {
    use crate::tools::guard::{Watched, changed_since};
    let real = PathBuf::from(r"D:\TrueAE\TRUEAE_V54_EXT");
    if !real.join("ModOrganizer.ini").is_file() {
        return;
    }
    let instance = doryx_core::Instance::open(&real).unwrap();
    let profile = instance.load_profile(Some("V5.4 NO-LORE")).unwrap();
    let mut watched: Vec<Watched> = profile
        .enabled_mod_folders()
        .filter(|m| !m.is_separator)
        .filter_map(|m| Some(Watched { name: m.name.clone(), dir: m.path.clone()? }))
        .collect();
    watched.push(Watched { name: "Data игры".into(), dir: instance.game.data_dir.clone() });
    let hours: u64 = std::env::var("DXMOD_GUARD_HOURS").ok().and_then(|h| h.parse().ok()).unwrap_or(2);
    let since = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
    for pass in ["first", "second"] {
        let t = Instant::now();
        let hits = changed_since(&watched, since);
        println!("{pass} walk: {} folders in {} ms; files written or created in the last {hours} h: {}", watched.len(), t.elapsed().as_millis(), hits.len());
        if pass == "first" {
            let mut per: Vec<(String, usize)> = Vec::new();
            for h in &hits {
                match per.iter_mut().find(|(n, _)| *n == h.name) {
                    Some((_, c)) => *c += 1,
                    None => per.push((h.name.clone(), 1)),
                }
            }
            for (name, n) in &per {
                println!("  {name}: {n}");
                if *n <= 5 {
                    for h in hits.iter().filter(|h| h.name == *name) {
                        println!("    {}", h.rel);
                    }
                }
            }
        }
    }
}

/// One real tool, headless, through the VFS: a copy of the owner's Pandora 4.4.0-beta (read
/// only from `D:\TrueAE`) in a temporary build with a dummy game, started by `runTool` with
/// `--auto_run --auto_close` (its own switches: run with the cached active patches, close when
/// done). Proves that Pandora reads the virtual Data (its cache file exists only in a mod) and
/// that its output lands in the output mod. `cargo test -p doryx-app real_pandora_headless --
/// --ignored --nocapture`
#[test]
#[ignore]
fn real_pandora_headless() {
    let _g = lock(&PROCESS_TESTS);
    let src = PathBuf::from(r"D:\TrueAE\TRUEAE_V54_EXT\mods\Pandora Behaviour Engine v4.4.0-beta");
    if !src.join("Pandora Behaviour Engine+.exe").is_file() {
        return;
    }
    // Never next to a Pandora the owner runs (the watchdog below stops Pandora by name).
    let running = doryx_vfs::pids_by_name("Pandora Behaviour Engine+.exe");
    assert!(running.is_empty(), "Pandora is running ({running:?}); close it first");
    let base = PathBuf::from(r"D:\DORYX-ModManager\target-work\tools\real-run");
    let _ = fs::remove_dir_all(&base);
    let inst = base.join("inst");
    let game = inst.join("Stock Game");
    let data = game.join("Data");
    let mods = inst.join("mods");
    let profile = inst.join(r"profiles\Default");
    // The copy of the tool (without its Settings.json: the game comes from --tesv).
    let pandora = mods.join("Pandora Behaviour Engine v4.4.0-beta");
    let mut stack = vec![src.clone()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(&src).unwrap().to_path_buf();
            if p.is_dir() {
                fs::create_dir_all(pandora.join(&rel)).unwrap();
                stack.push(p);
            } else if !rel.as_os_str().eq_ignore_ascii_case("Settings.json") {
                fs::create_dir_all(pandora.join(&rel).parent().unwrap()).unwrap();
                fs::copy(&p, pandora.join(&rel)).unwrap();
            }
        }
    }
    // The cache of active patches lives only in a mod: Pandora finds it through the VFS.
    write(
        &mods.join(r"Pandora Cache\Pandora_Engine\ActiveMods.json"),
        "[\n  {\n    \"code\": \"tkds\",\n    \"active\": true,\n    \"priority\": 1\n  }\n]",
    );
    fs::create_dir_all(mods.join("Pandora_Output")).unwrap();
    write(&game.join("SkyrimSE.exe"), "dummy game");
    write(&data.join("Skyrim.esm"), tes4(true, false, &[]));
    fs::create_dir_all(inst.join("overwrite")).unwrap();
    write(
        &inst.join("ModOrganizer.ini"),
        format!(
            "[General]\r\ngameName=Skyrim Special Edition\r\nselected_profile=@ByteArray(Default)\r\n\
             gamePath=@ByteArray({})\r\nversion=2.5.2\r\n\r\n[customExecutables]\r\nsize=1\r\n{}",
            qs(&game.display().to_string()),
            mo2_exe(
                1,
                "Pandora Behaviour Engine+",
                "./mods/Pandora Behaviour Engine v4.4.0-beta/Pandora Behaviour Engine+.exe",
                "--auto_run --auto_close",
                ""
            )
        ),
    );
    write(
        &profile.join("modlist.txt"),
        "# This file was automatically generated by Mod Organizer.\r\n+Pandora_Output\r\n+Pandora Cache\r\n+Pandora Behaviour Engine v4.4.0-beta\r\n",
    );
    write(&profile.join("plugins.txt"), "# This file was automatically generated by Mod Organizer.\r\n");
    write(&profile.join("settings.ini"), "[General]\r\nLocalSaves=false\r\nLocalSettings=true\r\n");
    write(&profile.join("Skyrim.ini"), "[General]\r\n");
    let docs = base.join(r"docs\My Games\Skyrim Special Edition");
    let lad = base.join(r"lad\Skyrim Special Edition");
    fs::create_dir_all(&docs).unwrap();
    fs::create_dir_all(&lad).unwrap();
    let appdata = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("Pandora_Behaviour_Engine+");
    let appdata_before: Vec<PathBuf> = fs::read_dir(&appdata).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    let data_before = tree(&data);

    let (sink, log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths {
                data_dir: base.join("dxmod-data"),
                usvfs_dir: PathBuf::from(env!("DXMOD_USVFS_SOURCE")),
                helper_exe: helpers_dir().join(doryx_vfs::HELPER_EXE),
            },
            user_dirs: Some(UserDirs { my_games: docs, local_app_data: lad }),
        },
        sink,
    );
    core.mark_ready();
    core.open_instance(&inst.display().to_string()).unwrap();
    let p = tool(&core.list_tools().unwrap(), "pandora").clone();
    println!("Pandora: {} v{:?} args {}", p.state, p.version, p.arguments);
    core.set_tool_output_mod("pandora", Some("Pandora_Output")).unwrap();
    // A watchdog: a GUI that does not close by itself is stopped after 4 minutes.
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let d2 = done.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        while !d2.load(std::sync::atomic::Ordering::SeqCst) {
            if start.elapsed() > Duration::from_secs(240) {
                for pid in doryx_vfs::pids_by_name("Pandora Behaviour Engine+.exe") {
                    let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).status();
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    let started = Instant::now();
    let r = core.run_tool("pandora");
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    println!("runTool after {:.1} s: {r:?}", started.elapsed().as_secs_f64());
    let r = r.unwrap();
    let out = crate::tools::run::snapshot_files(&mods.join("Pandora_Output"));
    let mut names: Vec<&String> = out.values().map(|(n, _)| n).collect();
    names.sort();
    println!("{} files in Pandora_Output, e.g. {:?}", names.len(), &names[..names.len().min(8)]);
    let engine_log = fs::read_to_string(mods.join(r"Pandora_Output\Engine.log")).unwrap_or_default();
    println!("Engine.log head:\n{}", engine_log.lines().take(14).collect::<Vec<_>>().join("\n"));
    assert_eq!(r.output_mod.as_deref(), Some("Pandora_Output"));
    assert!(r.new_files > 0, "{r:?}");
    assert!(out.keys().any(|k| k.ends_with(".hkx")), "behaviour files were built");
    assert_eq!(tree(&data), data_before, "the dummy game's Data stays clean");
    let st = game_states(&log);
    assert!(st.iter().any(|v| v["state"] == "running"));
    // What the copied exe left on C: (its window settings) is removed again.
    if let Ok(rd) = fs::read_dir(&appdata) {
        for e in rd.flatten() {
            if !appdata_before.contains(&e.path()) {
                println!("removing {}", e.path().display());
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    drop(core);
    println!("temporary build kept for inspection: {}", base.display());
}
