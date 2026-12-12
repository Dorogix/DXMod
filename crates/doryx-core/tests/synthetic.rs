//! End-to-end test on a synthetic MO2 instance in a temp folder: open, load the
//! profile, build the conflict index and plugin list, write the lists back and
//! check the Mod-Organizer-running guard.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_core::modlist::MO2_HEADER;
use doryx_core::platform;
use doryx_core::plugins::PluginProblem;
use doryx_core::{ConflictIndex, Error, Instance, ModKind, PluginList};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "doryx-core-e2e-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn write(&self, rel: &str, data: impl AsRef<[u8]>) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.0.join(rel)).unwrap()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A minimal SSE plugin: TES4 header record only (HEDR, CNAM, MAST/DATA, SNAM).
fn tes4(flags: u32, masters: &[&str]) -> Vec<u8> {
    fn sub(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(ty);
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
    }
    let mut body = Vec::new();
    let mut hedr = Vec::new();
    hedr.extend_from_slice(&1.71f32.to_le_bytes());
    hedr.extend_from_slice(&0i32.to_le_bytes());
    hedr.extend_from_slice(&0x800u32.to_le_bytes());
    sub(&mut body, b"HEDR", &hedr);
    sub(&mut body, b"CNAM", b"tester\0");
    for m in masters {
        let mut z = m.as_bytes().to_vec();
        z.push(0);
        sub(&mut body, b"MAST", &z);
        sub(&mut body, b"DATA", &[0u8; 8]);
    }
    sub(&mut body, b"SNAM", b"synthetic plugin\0");
    let mut out = b"TES4".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&44u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn crlf(lines: &[&str]) -> Vec<u8> {
    let mut s = format!("{MO2_HEADER}\r\n");
    for l in lines {
        s.push_str(l);
        s.push_str("\r\n");
    }
    s.into_bytes()
}

fn build_instance(t: &TempDir, cyrillic: &str) {
    let game = t.0.join("Stock Game");
    let game_escaped = game.to_string_lossy().replace('\\', "\\\\");
    t.write(
        "ModOrganizer.ini",
        format!(
            "[General]\r\ngameName=Skyrim Special Edition\r\nselected_profile=@ByteArray(Default)\r\n\
             gamePath=@ByteArray({game_escaped})\r\nversion=2.5.2\r\n\r\n[Settings]\r\nlog_level=1\r\n"
        ),
    );
    t.write("portable.txt", "");
    t.write("Stock Game/SkyrimSE.exe", "");
    t.write("Stock Game/Skyrim.ccc", "ccTest.esl\r\n");
    t.write("Stock Game/Data/Skyrim.esm", tes4(0x1, &[]));
    t.write("Stock Game/Data/Update.esm", tes4(0x1, &["Skyrim.esm"]));
    t.write("Stock Game/Data/ccTest.esl", tes4(0x201, &["Skyrim.esm"]));
    t.write(
        "mods/ModA/meta.ini",
        "[General]\r\nmodid=1\r\nversion=1.0\r\ncategory=\"5,\"\r\n",
    );
    t.write("mods/ModA/ModA.esp", tes4(0, &["Skyrim.esm"]));
    t.write("mods/ModA/textures/a.dds", "A");
    t.write("mods/ModB/ModB.esm", tes4(0x1, &["Skyrim.esm"]));
    t.write("mods/ModB/ModB.esp", tes4(0, &["ModB.esm", "ModA.esp"]));
    t.write("mods/ModB/Textures/A.dds", "B");
    t.write(
        &format!("mods/{cyrillic}/{cyrillic}.esp"),
        tes4(0, &["Skyrim.esm"]),
    );
    t.write(
        "mods/Light/Light.esp",
        tes4(0x200, &["Skyrim.esm", "Missing.esm"]),
    );
    t.write("mods/Off/Off.esp", tes4(0, &[]));
    t.write("mods/Main_separator/meta.ini", "[General]\r\n");
    t.write("mods/New Mod/new.esp", tes4(0, &[]));
    t.write("mods/Old_backup/x.txt", "");
    t.write("overwrite/textures/a.dds", "OW");

    let p = "profiles/Default";
    t.write(
        &format!("{p}/modlist.txt"),
        crlf(&[
            "+Light",
            &format!("+{cyrillic}"),
            "+ModB",
            "+ModA",
            "-Off",
            "+Main_separator",
            "*Creation Club: ccTest",
        ]),
    );
    let esp = format!("{cyrillic}.esp");
    let cp = platform::ansi_code_page();
    let mut plugins = format!("{MO2_HEADER}\r\n").into_bytes();
    for l in [
        "*ModB.esm",
        "*ModA.esp",
        "*ModB.esp",
        &format!("*{esp}"),
        "*Light.esp",
    ] {
        plugins.extend(platform::encode_code_page(cp, l).unwrap());
        plugins.extend_from_slice(b"\r\n");
    }
    t.write(&format!("{p}/plugins.txt"), plugins);
    t.write(
        &format!("{p}/loadorder.txt"),
        crlf(&[
            "Skyrim.esm",
            "Update.esm",
            "ccTest.esl",
            "ModB.esm",
            "ModA.esp",
            "ModB.esp",
            &esp,
            "Light.esp",
        ]),
    );
    t.write(&format!("{p}/lockedorder.txt"), crlf(&["ModA.esp|4"]));
    t.write(
        &format!("{p}/settings.ini"),
        "[General]\r\nLocalSaves=false\r\nLocalSettings=true\r\n",
    );
}

#[test]
fn synthetic_instance_end_to_end() {
    // Use a Cyrillic plugin name when the ANSI code page can hold it (1251 here),
    // otherwise an ASCII stand-in so the test still runs elsewhere.
    let cyr = if platform::encode_code_page(platform::ansi_code_page(), "Броня").is_some() {
        "Броня"
    } else {
        "Bronya"
    };
    let t = TempDir::new();
    build_instance(&t, cyr);

    let inst = Instance::open(&t.0).unwrap();
    assert!(inst.game.exe_exists);
    assert_eq!(inst.game.primary_plugins.len(), 6);

    let prof = inst.load_profile(None).unwrap();
    assert_eq!(prof.name, "Default");
    let order: Vec<(&str, u32, bool)> = prof
        .mods
        .iter()
        .map(|m| (m.name.as_str(), m.priority, m.enabled))
        .collect();
    assert_eq!(
        order,
        [
            ("Creation Club: ccTest", 0, true),
            ("Main_separator", 1, true),
            ("Off", 2, false),
            ("ModA", 3, true),
            ("ModB", 4, true),
            (cyr, 5, true),
            ("Light", 6, true),
            ("New Mod", 7, false),
            ("Old_backup", 8, false),
        ]
    );
    assert_eq!(prof.mods[0].kind, ModKind::Foreign);
    assert_eq!(prof.mods[8].kind, ModKind::Backup);
    assert_eq!(prof.modlist_report.inserted, ["New Mod"]);
    assert!(prof.modlist_report.needs_rewrite);
    assert_eq!(
        prof.find_mod("moda").unwrap().meta.as_ref().unwrap().mod_id,
        Some(1)
    );
    assert_eq!(prof.settings.local_saves, Some(false));

    let index = ConflictIndex::for_profile(&inst, &prof);
    let names: Vec<&str> = index.origins().iter().map(|o| o.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Data",
            "Main_separator",
            "ModA",
            "ModB",
            cyr,
            "Light",
            "Overwrite"
        ]
    );
    let dds = index.who_provides("textures/a.dds").unwrap();
    assert_eq!(dds.winner_name, "Overwrite");
    assert_eq!(dds.losers.len(), 2);
    let modb = index.origin_id("ModB").unwrap();
    assert!(index.stats(modb).overwritten_count == 1 && !index.stats(modb).fully_overwritten);

    let mut list = PluginList::load(&inst, &prof, Some(&index));
    let shown: Vec<(&str, Option<&str>)> = list
        .plugins
        .iter()
        .map(|p| (p.name.as_str(), p.index.as_deref()))
        .collect();
    let esp = format!("{cyr}.esp");
    assert_eq!(
        shown,
        [
            ("Skyrim.esm", Some("00")),
            ("Update.esm", Some("01")),
            ("ccTest.esl", Some("FE:000")),
            ("ModB.esm", Some("02")),
            ("ModA.esp", Some("03")),
            ("ModB.esp", Some("04")),
            (esp.as_str(), Some("05")),
            ("Light.esp", Some("FE:001")),
        ]
    );
    let light = list.find("light.esp").unwrap();
    assert!(light.light_flag && light.is_light && !light.is_master);
    assert_eq!(light.description.as_deref(), Some("synthetic plugin"));
    assert_eq!(list.find("ModA.esp").unwrap().locked_index, Some(4));
    assert!(list.lock_moves.is_empty());
    assert_eq!(
        list.problems,
        [PluginProblem::MissingMaster {
            plugin: "Light.esp".into(),
            master: "Missing.esm".into()
        }]
    );
    assert_eq!((list.counts.active_full, list.counts.active_light), (6, 2));

    // Header-only plugins have no new records, so every full non-primary plugin
    // is ESL-eligible.
    list.check_light_eligibility();
    let eligible: Vec<&str> = list
        .plugins
        .iter()
        .filter(|p| p.light_eligible == Some(true))
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(eligible, ["ModB.esm", "ModA.esp", "ModB.esp", esp.as_str()]);
    // The cached check («Помощник установки») answers the same, and a changed file is parsed
    // again (its size changes: not eligible once it cannot be parsed).
    let mut cache = doryx_core::plugins::LightCache::default();
    let mut copy = list.clone();
    copy.check_light_eligibility_cached(&mut cache);
    let again: Vec<(String, Option<bool>)> = copy.plugins.iter().map(|p| (p.name.clone(), p.light_eligible)).collect();
    let first: Vec<(String, Option<bool>)> = list.plugins.iter().map(|p| (p.name.clone(), p.light_eligible)).collect();
    assert_eq!(again, first);
    assert_eq!(cache.0.len(), 4);
    t.write("mods/ModA/ModA.esp", b"TES4garbage");
    copy.check_light_eligibility_cached(&mut cache);
    assert_eq!(copy.find("ModA.esp").unwrap().light_eligible, None);
    assert_eq!(copy.find("ModB.esp").unwrap().light_eligible, Some(true));
    t.write("mods/ModA/ModA.esp", tes4(0, &["Skyrim.esm"]));

    // Writing the lists back reproduces the MO2-format files byte for byte.
    let before = (
        t.read("profiles/Default/plugins.txt"),
        t.read("profiles/Default/loadorder.txt"),
        t.read("profiles/Default/lockedorder.txt"),
    );
    let unencodable = inst.write_plugin_list("Default", &list).unwrap();
    assert!(unencodable.is_empty());
    assert!(t.read("profiles/Default/plugins.txt") == before.0);
    assert!(t.read("profiles/Default/loadorder.txt") == before.1);
    assert!(t.read("profiles/Default/lockedorder.txt") == before.2);

    // modlist.txt gets the inserted mod on top, like MO2's rewrite.
    inst.write_modlist("Default", &prof.mods).unwrap();
    let modlist = String::from_utf8(t.read("profiles/Default/modlist.txt")).unwrap();
    assert!(modlist.starts_with(&format!("{MO2_HEADER}\r\n-New Mod\r\n+Light\r\n")));
    assert!(modlist.ends_with("+Main_separator\r\n*Creation Club: ccTest\r\n"));
    let reloaded = inst.load_profile(Some("Default")).unwrap();
    assert!(!reloaded.modlist_report.needs_rewrite);
}

#[cfg(windows)]
#[test]
fn writes_are_refused_while_mod_organizer_runs() {
    let t = TempDir::new();
    build_instance(&t, "Bronya");
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into());
    let fake = t.0.join("ModOrganizer.exe");
    std::fs::copy(system.join("System32").join("cmd.exe"), &fake).unwrap();

    let inst = Instance::open(&t.0).unwrap();
    assert!(inst.portable, "ModOrganizer.exe next to the ini");
    assert!(!inst.mo2_running().unwrap());

    let mut child = std::process::Command::new(&fake)
        .args(["/c", "ping -n 30 127.0.0.1 >nul"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let wait_for = |want: bool| {
        for _ in 0..50 {
            if inst.mo2_running().unwrap() == want {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    };
    let seen = wait_for(true);
    let pid = inst.mo2_process().unwrap();
    let before = t.read("profiles/Default/loadorder.txt");
    let result = inst.write_loadorder("Default", &["Skyrim.esm"]);
    let _ = child.kill();
    let _ = child.wait();

    assert!(seen, "fake Mod Organizer not detected");
    assert_eq!(pid, Some(child.id()));
    assert!(
        matches!(result, Err(Error::Mo2Running { .. })),
        "{result:?}"
    );
    assert!(
        t.read("profiles/Default/loadorder.txt") == before,
        "file untouched"
    );
    assert!(wait_for(false));
    inst.write_loadorder("Default", &["Skyrim.esm"]).unwrap();
}
