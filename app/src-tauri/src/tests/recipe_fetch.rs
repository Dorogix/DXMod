//! «Коллекции Nexus» E3 «Скачивание» (= «Рецепты» D3) against the loopback Nexus look-alike
//! (`doryx_nexus::mock`; the key goes to a TEST credential target, removed afterwards; no real
//! network, no real key). Premium: the files downloaded through the queue, checked (a wrong MD5
//! fails, the archive stays), installed (two lines of one file: one download, two folders), the
//! profile laid out in the recipe's order, a file found in Downloads not downloaded, Nexus
//! refusals (404 / 403) failed while the rest goes on, «удалять архивы» deleting only the install's
//! own downloads, the undo leaving Downloads alone. A free account: the page opens in the
//! browser (a recorder), the link of that very file moves on, another file's link does not, the
//! page again, a skip; a plan with nothing installed yet makes a profile of its section first. A
//! stop and «Продолжить» (the paused download goes on with a range); a power cut and a restart
//! (nothing installed twice); a 429 waited out and a spent limit stopping the part; a collection
//! (E2's plugins outside the author's list); a plain D2 without `fetch` as before. A download the
//! user started taken over but never deleted; an archive of another size failed; a free account's
//! stale link waiting for its page again; a download paused in «Загрузки», no connection and a
//! revoked key stopping the part with the reason. E4: «latest» along update chains (two and three
//! steps, a circle, one `files.json` per mod kept over a stop), «prefer» (archived, old version,
//! gone, refused once), a free account's page of the newer file.

use super::*;

use std::collections::BTreeSet;
use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_nexus::credentials;
use doryx_nexus::mock::{MockConfig, MockFile, MockMod, MockServer};
use doryx_nexus::{DownloadState, Enqueue, JobSource};
use serde_json::json;

use super::recipe_run::set_game_version;
use crate::api::{
    RecipeFetchState as FState, RecipeInstallAction as Act, RecipeInstallLeft,
    RecipeInstallOptions, RecipeInstallRun, RecipeInstallRunState as RunState,
};
use crate::recipes::run::{CUT_NOTE, JOURNAL, LISTS_BEFORE, NOT_WAITING, STOPPED_NOTE, paused_in_downloads};

const KEY: &str = "mock-api-key-0001";
const SEP: &str = "Скачанное_separator";

/// A per-test credential target; deleted on drop.
struct TestTarget(String);

impl TestTarget {
    fn new(tag: &str) -> TestTarget {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = format!(
            "{}-apptest-fetch-{tag}-{}-{}",
            credentials::KEY_TARGET,
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        );
        assert_ne!(t, credentials::KEY_TARGET);
        TestTarget(t)
    }
}

impl Drop for TestTarget {
    fn drop(&mut self) {
        let _ = credentials::delete(&self.0);
    }
}

fn esp() -> Vec<u8> {
    tes4(false, false, &["Skyrim.esm"])
}

fn zip_bytes(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        for (name, data) in files {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

/// A Nexus file of the tests: its mod's name is the line's, its archive holds `<plugin>.esp`.
#[derive(Clone)]
struct NFile {
    name: &'static str,
    mod_id: i64,
    file_id: i64,
    archive: String,
    data: Vec<u8>,
}

fn nfile(name: &'static str, mod_id: i64, file_id: i64, plugin: &str) -> NFile {
    nfile_sized(name, mod_id, file_id, plugin, 0)
}

/// With `pad` bytes of a stored texture (a slow download).
fn nfile_sized(name: &'static str, mod_id: i64, file_id: i64, plugin: &str, pad: usize) -> NFile {
    let mut files = vec![(format!("{plugin}.esp"), esp()), (format!("textures/{plugin}.dds"), format!("{name} texture").into_bytes())];
    if pad > 0 {
        // Bytes that do not compress (an LCG): the archive is as big as asked.
        let mut x: u64 = 0x2545_f491_4f6c_dd1d ^ mod_id as u64;
        let noise = (0..pad)
            .map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (x >> 33) as u8
            })
            .collect();
        files.push(("textures/big.bin".into(), noise));
    }
    let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
    NFile {
        name,
        mod_id,
        file_id,
        archive: format!("{name}-{mod_id}-1-0.zip"),
        data: zip_bytes(&refs),
    }
}

fn md5(data: &[u8]) -> String {
    doryx_nexus::md5::md5_hex(data)
}

/// A recipe line of a Nexus file (`md5`: the recipe's; "" = none).
fn line(f: &NFile, md5: &str, extra: Value) -> Value {
    let mut source = json!({"type": "nexus", "modId": f.mod_id, "fileId": f.file_id, "fileName": f.archive, "size": f.data.len(), "version": "1.0"});
    if !md5.is_empty() {
        source["md5"] = json!(md5);
    }
    if let Value::Object(m) = extra {
        for (k, v) in m {
            source[k] = v;
        }
    }
    json!({"name": f.name, "enabled": true, "source": source})
}

fn sep_line() -> Value {
    json!({"name": SEP, "kind": "separator", "enabled": false})
}

/// A recipe zip of `mods` with the plugins `plugins` (all active) in this order.
fn recipe(dir: &Path, name: &str, mods: Value, plugins: &[&str]) -> PathBuf {
    let mut order = vec!["Skyrim.esm"];
    order.extend_from_slice(plugins);
    let j = json!({
        "format": "dxmod-recipe", "schema": 1, "name": name, "author": "Я", "version": "1.0",
        "created": "2026-12-09T12:00:00+02:00", "dxmod": "0.1.0",
        "game": {"id": "skyrimse", "runtime": "1.6.1170", "needs": []},
        "adult": null, "base": null,
        "profile": {"name": "P", "files": {}, "settings": {}},
        "modOrder": "priority-ascending", "mods": mods,
        "plugins": {"loadorder": order, "active": plugins, "locked": []},
        "overwrite": null
    });
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{name}.dxrecipe"));
    fs::write(&path, zip_bytes(&[("recipe.json", serde_json::to_vec(&j).unwrap())])).unwrap();
    path
}

fn server(premium: bool, files: &[&NFile]) -> MockServer {
    let s = MockServer::start(MockConfig { premium, ..MockConfig::default() });
    for f in files {
        add(&s, f);
    }
    s
}

fn add(s: &MockServer, f: &NFile) {
    s.add_mod(MockMod {
        mod_id: f.mod_id,
        name: f.name.into(),
        version: "1.0".into(),
        category_id: 1,
        author: "Mock Author".into(),
        summary: "Mock".into(),
    });
    s.add_file(MockFile {
        mod_id: f.mod_id,
        file_id: f.file_id,
        name: format!("{} Main", f.name),
        file_name: f.archive.clone(),
        version: "1.0".into(),
        category_id: 1,
        data: f.data.clone(),
    });
}

/// `f`'s archive and its MO2 `.meta` in Downloads.
fn put_download(dl: &Path, f: &NFile) {
    write(&dl.join(&f.archive), &f.data);
    write(
        &dl.join(format!("{}.meta", f.archive)),
        format!("[General]\r\ngameName=skyrimse\r\nmodID={}\r\nfileID={}\r\nversion=1.0\r\n", f.mod_id, f.file_id),
    );
}

fn fopts(path: &Path, delete: bool) -> RecipeInstallOptions {
    RecipeInstallOptions {
        path: path.display().to_string(),
        profile_name: String::new(),
        fetch: true,
        delete_archives: delete,
    }
}

fn connect(core: &Core, s: &MockServer, target: &TestTarget) {
    core.nexus.use_test_server(&s.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
}

fn nxm(f: &NFile) -> String {
    format!(
        "nxm://skyrimspecialedition/mods/{}/files/{}?key=mock-nxm-key&expires={}&user_id=4242",
        f.mod_id,
        f.file_id,
        doryx_nexus::now_secs() + 3600
    )
}

fn wait_for<T>(what: &str, secs: u64, f: impl Fn() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(secs), "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn lines(p: &Path) -> Vec<String> {
    fs::read_to_string(p)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn names(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

fn journal(f: &Fake, run: &RecipeInstallRun) -> Value {
    serde_json::from_slice(&fs::read(f.inst.join(r"dxmod\recipes").join(&run.id).join(JOURNAL)).unwrap()).unwrap()
}

fn live(core: &Core, path: &Path) -> RecipeInstallRun {
    core.get_recipe_install(&path.display().to_string()).unwrap().unwrap()
}

/// Runs the install on its own thread (it returns when the download part ends).
fn spawn_install(core: &Arc<Core>, o: RecipeInstallOptions) -> std::thread::JoinHandle<RecipeInstallRun> {
    let c = core.clone();
    std::thread::spawn(move || c.install_recipe(&o).unwrap())
}

#[test]
fn premium_downloads_check_install_and_lay_out_the_profile() {
    let p = fake_instance("recipe-fetch-premium");
    let dl = p.inst.join("downloads");
    let local = nfile("Local", 706, 7061, "Local");
    let alpha = nfile("Alpha", 700, 7001, "Alpha");
    let beta = nfile("Beta", 701, 7011, "Beta");
    let gamma = nfile("Gamma", 702, 7021, "Gamma");
    let delta = nfile("Delta", 703, 7031, "Delta");
    let gone = nfile("Gone", 704, 7041, "Gone");
    let hidden = nfile("Hidden", 705, 7051, "Hidden");
    let server = server(true, &[&alpha, &beta, &gamma, &delta, &hidden]);
    server.set(|c| c.forbidden_mods = vec![705]);
    put_download(&dl, &local);
    let mut twin = line(&gamma, "", json!({}));
    twin["name"] = json!("Gamma Twin");
    let path = recipe(
        &p.base.join("lab"),
        "Скачать всё",
        json!([
            sep_line(),
            line(&local, "", json!({})),
            line(&alpha, &md5(&alpha.data), json!({})),
            line(&beta, "0123456789abcdef0123456789abcdef", json!({})),
            line(&gamma, "", json!({})),
            line(&delta, &md5(&delta.data), json!({})),
            line(&gone, "", json!({})),
            line(&hidden, "", json!({})),
            twin
        ]),
        &["Delta.esp", "Gamma.esp", "Alpha.esp", "Local.esp", "Beta.esp"],
    );
    let target = TestTarget::new("premium");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let plan = core.plan_recipe_install(&fopts(&path, true)).unwrap();
    let acts: Vec<(&str, Act)> = plan.rows.iter().map(|r| (r.name.as_str(), r.action)).collect();
    assert_eq!(
        acts,
        [
            ("Скачанное", Act::Separator),
            ("Local", Act::Install),
            ("Alpha", Act::Download),
            ("Beta", Act::Download),
            ("Gamma", Act::Download),
            ("Delta", Act::Download),
            ("Gone", Act::Download),
            ("Hidden", Act::Download),
            ("Gamma Twin", Act::Download),
        ]
    );
    let others = [tree(&p.profile), tree(&p.inst.join(r"profiles\Second"))];
    // «Delta» lands in Downloads while D2 installs «Local»: the download part takes it from there.
    let (dl2, delta2) = (dl.clone(), delta.clone());
    core.set_recipe_run_hook(Some(Arc::new(move |i| {
        if i == 0 {
            put_download(&dl2, &delta2);
        }
    })));
    let run = core.install_recipe(&fopts(&path, true)).unwrap();
    core.set_recipe_run_hook(None);
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    let f = run.fetch.clone().unwrap();
    assert_eq!((f.state, f.premium, f.total, f.delete_archives), (FState::Done, true, 6, true));
    assert_eq!((f.from_downloads, f.downloaded, f.installed), (1, 4, 3));
    assert_eq!(f.bytes, (alpha.data.len() + beta.data.len() + gamma.data.len()) as u64);
    let sizes = [&alpha, &beta, &gamma, &delta, &gone, &hidden].iter().map(|x| x.data.len() as u64).sum::<u64>();
    assert_eq!(f.total_bytes, Some(sizes));
    assert_eq!((f.waiting.clone(), f.skipped.clone(), f.speed_bps, f.eta_seconds), (None, vec![], None, None));
    assert!(f.rate.daily.is_some() && f.rate.hourly.is_some(), "{:?}", f.rate);
    let reasons: Vec<(&str, &str)> = f.failed.iter().map(|x| (x.name.as_str(), x.reason.as_str())).collect();
    assert_eq!(
        reasons,
        [
            ("Beta", "MD5 архива «Beta-701-1-0.zip» не совпал с рецептом — мод не поставлен, архив оставлен в «Загрузках»."),
            ("Gone", "На Nexus Mods не найден файл 7041 мода 704 (404): он удалён, скрыт автором или номер неверный."),
            ("Hidden", "Nexus Mods отказал в доступе (403): This mod is not available"),
        ]
    );
    // Folders: Local by D2, the rest by the download part; one file, two folders.
    assert_eq!((run.installed, run.in_profile, run.failed.len()), (5, 5, 0));
    assert_eq!(run.left, [RecipeInstallLeft { action: Act::Download, mods: 3 }]);
    assert!(run.warnings.contains(&"Не скачано или не поставлено: 3 файла — причины в списке.".to_string()), "{:?}", run.warnings);
    for m in ["Alpha", "Gamma", "Gamma Twin", "Delta"] {
        assert!(p.mods.join(m).join(format!("{}.esp", m.split(' ').next().unwrap())).is_file(), "{m}");
        let meta = fs::read_to_string(p.mods.join(m).join("meta.ini")).unwrap().to_lowercase();
        assert!(meta.contains("modid=70"), "{m}: {meta}");
    }
    assert!(!p.mods.join("Beta").exists() && !p.mods.join("Gone").exists() && !p.mods.join("Hidden").exists());
    // The profile in the recipe's order: mods and plugins.
    let prof = p.inst.join(r"profiles\Скачать всё");
    assert_eq!(lines(&prof.join("modlist.txt")), ["+Gamma Twin", "+Delta", "+Gamma", "+Alpha", "+Local", &format!("-{SEP}")]);
    assert_eq!(lines(&prof.join("loadorder.txt")), ["Skyrim.esm", "Delta.esp", "Gamma.esp", "Alpha.esp", "Local.esp"]);
    assert_eq!(lines(&prof.join("plugins.txt")), ["*Delta.esp", "*Gamma.esp", "*Alpha.esp", "*Local.esp"]);
    assert_eq!(run.plugins.left_out, ["Beta.esp"]);
    // The lists before the layout are kept.
    let before = p.inst.join(r"dxmod\recipes").join(&run.id).join(LISTS_BEFORE);
    assert_eq!(lines(&before.join("modlist.txt")), ["+Local", &format!("-{SEP}")]);
    // Downloads: the install's own archives deleted (and their .meta), the found one, the D2 one and
    // the one with the wrong MD5 kept; «Delta» never downloaded.
    let want: BTreeSet<String> = ["Local-706-1-0.zip", "Delta-703-1-0.zip", "Beta-701-1-0.zip"]
        .iter()
        .flat_map(|a| [a.to_string(), format!("{a}.meta")])
        .collect();
    assert_eq!(names(&dl), want);
    assert_eq!(server.count("mods/703/files/7031/download_link.json"), 0);
    assert_eq!(server.count("mods/702/files/7021/download_link.json"), 1, "one file, one download");
    // The journal: each file's state and whether DXMod downloaded it.
    let j = journal(&p, &run);
    let jf: Vec<(String, String, bool, bool)> = j["fetch"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["name"].as_str().unwrap().into(), x["state"].as_str().unwrap().into(), x["ours"] == true, x["fromDownloads"] == true))
        .collect();
    assert_eq!(
        jf,
        [
            ("Alpha".into(), "installed".into(), true, false),
            ("Beta".into(), "failed".into(), true, false),
            ("Gamma".into(), "installed".into(), true, false),
            ("Delta".into(), "installed".into(), false, true),
            ("Gone".into(), "failed".into(), true, false),
            ("Hidden".into(), "failed".into(), true, false),
        ]
    );
    assert_eq!(j["steps"].as_array().unwrap().iter().filter(|s| s["fetched"] == true).count(), 4);
    // One timeline event of the part.
    let evs = core.timeline_all_events();
    assert!(evs.iter().any(|e| e.title == "Скачивание для рецепта «Скачать всё»" && e.profile == "Скачать всё"), "{:?}", evs.iter().map(|e| &e.title).collect::<Vec<_>>());
    assert_eq!([tree(&p.profile), tree(&p.inst.join(r"profiles\Second"))], others, "other profiles untouched");

    // The undo takes the folders of the download part too; Downloads stay.
    let dl_before = tree(&dl);
    let u = core.undo_recipe_install(&run.id).unwrap();
    assert_eq!(u.state, RunState::Undone);
    for m in ["Local", "Alpha", "Gamma", "Gamma Twin", "Delta"] {
        assert!(!p.mods.join(m).exists(), "{m}");
    }
    assert_eq!(tree(&dl), dl_before);
    assert_eq!(u.fetch.unwrap().state, FState::Done);
    drop(core);
    cleanup(&p);
}

/// A free account; a plan with nothing installed yet.
#[test]
fn a_free_account_opens_each_page_and_moves_on_with_its_link() {
    let p = fake_instance("recipe-fetch-free");
    let uno = nfile("Uno", 800, 8001, "Uno");
    let dos = nfile("Dos", 801, 8011, "Dos");
    let tres = nfile("Tres", 802, 8021, "Tres");
    let other = nfile("Other", 900, 9001, "Other");
    let server = server(false, &[&uno, &dos, &tres, &other]);
    let path = recipe(
        &p.base.join("lab"),
        "Бесплатно",
        json!([sep_line(), line(&uno, &md5(&uno.data), json!({})), line(&dos, "", json!({})), line(&tres, "", json!({"state": "archived"}))]),
        &["Uno.esp", "Dos.esp", "Tres.esp"],
    );
    let target = TestTarget::new("free");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let urls: Arc<Mutex<Vec<String>>> = Arc::default();
    let u = urls.clone();
    core.set_url_opener(Arc::new(move |url: &str| {
        lock(&u).push(url.to_string());
        Ok(())
    }));
    let plan = core.plan_recipe_install(&fopts(&path, false)).unwrap();
    // Nothing there, nothing to install now: only the downloads.
    assert!(plan.counts.iter().all(|c| matches!(c.action, Act::Download | Act::Separator)), "{:?}", plan.counts);
    assert_eq!(core.open_recipe_fetch_page().unwrap_err().0, NOT_WAITING);
    let t = spawn_install(&core, fopts(&path, false));
    let page = |f: &NFile, extra: &str| {
        format!("https://www.nexusmods.com/skyrimspecialedition/mods/{}?tab=files&file_id={}{extra}&nmm=1", f.mod_id, f.file_id)
    };
    wait_for("the first page", 30, || (lock(&urls).len() == 1).then_some(()));
    assert_eq!(lock(&urls)[0], page(&uno, ""));
    let r = live(&core, &path);
    let f = r.fetch.clone().unwrap();
    assert_eq!((r.state, f.state, f.premium, f.total), (RunState::Running, FState::WaitingClick, false, 3));
    let w = f.waiting.unwrap();
    assert_eq!((w.name.as_str(), w.mod_id, w.file_id, w.index, w.page.as_str()), ("Uno", 800, 8001, 1, page(&uno, "").as_str()));
    // The profile is there already: its section only, filled as files arrive.
    let prof = p.inst.join(r"profiles\Бесплатно");
    assert_eq!(lines(&prof.join("modlist.txt")), [format!("-{SEP}")]);
    // Another file's link: an ordinary download, the page of «Uno» still waits.
    core.start_nxm_download(&nxm(&other)).unwrap();
    wait_for("the other download", 30, || {
        core.nexus_downloads().list().iter().any(|j| j.mod_id == Some(900) && j.state == DownloadState::Done).then_some(())
    });
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(lock(&urls).len(), 1);
    assert_eq!(live(&core, &path).fetch.unwrap().waiting.unwrap().name, "Uno");
    // The link of «Uno»: the next page opens at once.
    core.start_nxm_download(&nxm(&uno)).unwrap();
    wait_for("the second page", 30, || (lock(&urls).len() == 2).then_some(()));
    assert_eq!(lock(&urls)[1], page(&dos, ""));
    assert_eq!(live(&core, &path).fetch.unwrap().waiting.unwrap().index, 2);
    // The page again, then «Пропустить»: the archived file's page.
    core.open_recipe_fetch_page().unwrap();
    assert_eq!(lock(&urls).len(), 3);
    assert_eq!(lock(&urls)[2], page(&dos, ""));
    core.skip_recipe_fetch_file().unwrap();
    wait_for("the third page", 30, || (lock(&urls).len() == 4).then_some(()));
    assert_eq!(lock(&urls)[3], page(&tres, "&category=archived"));
    core.start_nxm_download(&nxm(&tres)).unwrap();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    let f = run.fetch.clone().unwrap();
    assert_eq!((f.state, f.total, f.downloaded, f.installed, f.from_downloads), (FState::Done, 3, 2, 2, 0));
    assert_eq!((f.skipped.as_slice(), f.failed.is_empty(), f.eta_seconds), (["Dos".to_string()].as_slice(), true, None));
    assert_eq!(f.bytes, (uno.data.len() + tres.data.len()) as u64);
    assert_eq!(lines(&prof.join("modlist.txt")), ["+Tres", "+Uno", &format!("-{SEP}")]);
    assert_eq!(lines(&prof.join("loadorder.txt")), ["Skyrim.esm", "Uno.esp", "Tres.esp"]);
    assert!(run.warnings.contains(&"Пропущено: 1 файл — их можно скачать позже.".to_string()), "{:?}", run.warnings);
    assert_eq!(run.left, [RecipeInstallLeft { action: Act::Download, mods: 1 }]);
    // The other file stays an ordinary download; archives stay (not asked to delete).
    let dl = names(&p.inst.join("downloads"));
    for a in [&uno.archive, &tres.archive, &other.archive] {
        assert!(dl.contains(a.as_str()), "{a}: {dl:?}");
    }
    assert!(!p.mods.join("Other").exists());
    assert_eq!(core.skip_recipe_fetch_file().unwrap_err().0, NOT_WAITING);
    assert_eq!(core.open_recipe_fetch_page().unwrap_err().0, NOT_WAITING);
    drop(core);
    cleanup(&p);
}

/// «Остановить» while a file downloads; «Продолжить» goes on with the paused download.
#[test]
fn a_stopped_download_part_goes_on_where_it_stopped() {
    let p = fake_instance("recipe-fetch-stop");
    let slow = nfile_sized("Slow", 810, 8101, "Slow", 400_000);
    let quick = nfile("Quick", 811, 8111, "Quick");
    let server = server(true, &[&slow, &quick]);
    server.set(|c| {
        c.cdn_chunk = 8 * 1024;
        c.cdn_delay = Duration::from_millis(40);
    });
    let path = recipe(&p.base.join("lab"), "Стоп", json!([line(&slow, &md5(&slow.data), json!({})), line(&quick, "", json!({}))]), &["Slow.esp", "Quick.esp"]);
    let target = TestTarget::new("stop");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let t = spawn_install(&core, fopts(&path, false));
    wait_for("bytes of the slow file", 60, || {
        let r = core.get_recipe_install(&path.display().to_string()).ok()??;
        let f = r.fetch?;
        (f.state == FState::Downloading && f.bytes > 0).then_some(())
    });
    core.stop_recipe_install();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    assert_eq!((run.can_resume, run.warnings.as_slice()), (true, [STOPPED_NOTE.to_string()].as_slice()));
    assert_eq!(run.fetch.as_ref().unwrap().state, FState::Stopped);
    let job = core.nexus_downloads().list().into_iter().find(|j| j.mod_id == Some(810)).unwrap();
    assert_eq!(job.state, DownloadState::Paused);
    assert!(!p.mods.join("Slow").exists());
    server.set(|c| c.cdn_delay = Duration::ZERO);
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    let f = done.fetch.unwrap();
    assert_eq!((f.installed, f.failed.len()), (2, 0));
    assert!(p.mods.join(r"Slow\Slow.esp").is_file() && p.mods.join(r"Quick\Quick.esp").is_file());
    // The paused file went on from where it was.
    let ranged = server.requests().iter().any(|r| r.path.contains("/cdn/810/8101/") && r.range.as_deref().is_some_and(|x| x != "bytes=0-"));
    assert!(ranged, "{:?}", server.requests().iter().filter(|r| r.path.contains("/cdn/")).map(|r| (&r.path, &r.range)).collect::<Vec<_>>());
    let staged: BTreeSet<String> = core.recipe_staged().into_iter().collect();
    assert_eq!(staged, ["Quick".to_string(), "Slow".to_string()].into(), "each folder once");
    assert_eq!(core.recipe_staged().len(), 2);
    drop(core);
    cleanup(&p);
}

/// A power cut after the first file (its last step «working» with its folder made) and a
/// restart: «Продолжить» goes on, nothing is installed twice.
#[test]
fn a_cut_download_part_goes_on_after_a_restart_without_repeats() {
    let p = fake_instance("recipe-fetch-cut");
    let a = nfile("Aa", 820, 8201, "Aa");
    let b = nfile("Bb", 821, 8211, "Bb");
    let c = nfile("Cc", 822, 8221, "Cc");
    let server = server(true, &[&a, &b, &c]);
    let path = recipe(&p.base.join("lab"), "Обрыв", json!([line(&a, "", json!({})), line(&b, "", json!({})), line(&c, "", json!({}))]), &["Aa.esp", "Bb.esp", "Cc.esp"]);
    let target = TestTarget::new("cut");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let weak = Arc::downgrade(&core);
    core.set_recipe_fetch_hook(Some(Arc::new(move |_| {
        if let Some(c) = weak.upgrade() {
            c.stop_recipe_install();
        }
    })));
    let run = core.install_recipe(&fopts(&path, false)).unwrap();
    core.set_recipe_fetch_hook(None);
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    let first = core.recipe_staged();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(run.fetch.as_ref().unwrap().installed, 1, "placed at the stop");
    // The cut: the run was going on, the first folder's step was being made (its folder is there).
    let jpath = p.inst.join(r"dxmod\recipes").join(&run.id).join(JOURNAL);
    let mut j: Value = serde_json::from_slice(&fs::read(&jpath).unwrap()).unwrap();
    j["state"] = "running".into();
    for s in j["steps"].as_array_mut().unwrap() {
        if s["name"] == first[0].as_str() {
            s["state"] = "working".into();
        }
    }
    fs::write(&jpath, serde_json::to_vec_pretty(&j).unwrap()).unwrap();
    let cut = live(&core, &path);
    assert_eq!((cut.state, cut.can_resume, cut.warnings.as_slice()), (RunState::Stopped, true, [CUT_NOTE.to_string()].as_slice()));
    assert_eq!(cut.fetch.unwrap().state, FState::Stopped);
    drop(core);
    // A restart: the queue comes back from its file.
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    let mut all: Vec<String> = first.iter().cloned().chain(core.recipe_staged()).collect();
    all.sort();
    assert_eq!(all, ["Aa", "Bb", "Cc"], "every folder made once");
    assert_eq!(done.fetch.unwrap().installed, 3);
    let j: Value = serde_json::from_slice(&fs::read(&jpath).unwrap()).unwrap();
    assert_eq!(j["steps"].as_array().unwrap().len(), 3);
    assert_eq!(lines(&p.inst.join(r"profiles\Обрыв\modlist.txt")), ["+Cc", "+Bb", "+Aa"]);
    drop(core);
    cleanup(&p);
}

/// A 429 with a short wait is waited out; a spent limit stops the part with the reason.
#[test]
fn the_rate_limit_is_waited_out_or_stops_the_part() {
    let p = fake_instance("recipe-fetch-429");
    let a = nfile("Limit A", 830, 8301, "LimitA");
    let b = nfile("Limit B", 831, 8311, "LimitB");
    let server = server(true, &[&a, &b]);
    let path = recipe(&p.base.join("lab"), "Лимит", json!([line(&a, "", json!({})), line(&b, "", json!({}))]), &["LimitA.esp", "LimitB.esp"]);
    let target = TestTarget::new("429");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    // A short pause: the part waits, then goes on.
    server.set(|c| {
        c.rate_limited = true;
        c.retry_after = Some(1);
    });
    let t = spawn_install(&core, fopts(&path, false));
    wait_for("a 429", 30, || server.requests().iter().any(|r| r.status == 429).then_some(()));
    server.set(|c| c.rate_limited = false);
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!(run.fetch.as_ref().unwrap().installed, 2);
    let undone = core.undo_recipe_install(&run.id).unwrap();
    assert_eq!(undone.state, RunState::Undone);
    // A spent limit: stopped, the reason said; later it goes on.
    for x in [&a, &b] {
        let _ = fs::remove_file(p.inst.join("downloads").join(&x.archive));
        let _ = fs::remove_file(p.inst.join("downloads").join(format!("{}.meta", x.archive)));
    }
    for j in core.nexus_downloads().list() {
        core.nexus_downloads().remove(&j.id, false).unwrap();
    }
    server.set(|c| {
        c.rate_limited = true;
        c.retry_after = Some(7200);
    });
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let run = core.install_recipe(&fopts(&path, false)).unwrap();
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    assert!(run.can_resume);
    assert!(
        run.warnings.iter().any(|w| w.starts_with("Лимит запросов к Nexus Mods исчерпан: скачивание остановлено. Попробуйте снова через 120 мин.")),
        "{:?}",
        run.warnings
    );
    assert_eq!(run.fetch.as_ref().unwrap().state, FState::Stopped);
    server.set(|c| c.rate_limited = false);
    core.nexus.retarget_for_test(&server.api_base);
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    assert_eq!(done.fetch.unwrap().installed, 2);
    drop(core);
    cleanup(&p);
}

/// MO2 started while files download: nothing is written, the part stops with the reason.
#[test]
fn mo2_running_stops_the_part_before_anything_is_written() {
    let p = fake_instance("recipe-fetch-mo2");
    let a = nfile_sized("Mo A", 840, 8401, "MoA", 300_000);
    let server = server(true, &[&a]);
    server.set(|c| {
        c.cdn_chunk = 4 * 1024;
        c.cdn_delay = Duration::from_millis(60);
    });
    let path = recipe(&p.base.join("lab"), "Занято", json!([sep_line(), line(&a, "", json!({}))]), &["MoA.esp"]);
    let target = TestTarget::new("mo2");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let _g = lock(&PROCESS_TESTS);
    let t = spawn_install(&core, fopts(&path, false));
    wait_for("the download", 60, || {
        let f = core.get_recipe_install(&path.display().to_string()).ok()??.fetch?;
        (f.bytes > 0).then_some(())
    });
    let mo2 = p.inst.join("ModOrganizer.exe");
    fs::copy(probe_exe(), &mo2).unwrap();
    let mut child = std::process::Command::new(&mo2).args(["--sleep", "20000"]).current_dir(&p.base).spawn().unwrap();
    server.set(|c| c.cdn_delay = Duration::ZERO);
    let run = t.join().unwrap();
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_file(&mo2);
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    assert!(run.warnings.iter().any(|w| w.starts_with("Сначала закройте Mod Organizer 2")), "{:?}", run.warnings);
    assert!(!p.mods.join("Mo A").exists(), "not installed while MO2 runs");
    assert!(run.can_resume);
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    assert!(p.mods.join(r"Mo A\MoA.esp").is_file());
    drop(core);
    cleanup(&p);
}

/// The profile is laid out in batches while files arrive.
#[test]
fn the_profile_is_laid_out_in_batches() {
    let p = fake_instance("recipe-fetch-batch");
    let files: Vec<NFile> = (0..3).map(|i| nfile(["B1", "B2", "B3"][i], 850 + i as i64, 8501 + i as i64 * 10, ["Bone", "Btwo", "Bthree"][i])).collect();
    let server = server(true, &files.iter().collect::<Vec<_>>());
    let path = recipe(&p.base.join("lab"), "Пачки", json!(files.iter().map(|f| line(f, "", json!({}))).collect::<Vec<_>>()), &["Bone.esp", "Btwo.esp", "Bthree.esp"]);
    let target = TestTarget::new("batch");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.set_recipe_fetch_batch(Some(1));
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
    let (s2, prof) = (seen.clone(), p.inst.join(r"profiles\Пачки\modlist.txt"));
    core.set_recipe_fetch_hook(Some(Arc::new(move |_| {
        // Before this install is laid out: the earlier ones are in the profile already.
        let n = fs::read_to_string(&prof).map(|t| t.lines().filter(|l| l.starts_with('+')).count()).unwrap_or(0);
        lock(&s2).push(n);
    })));
    let run = core.install_recipe(&fopts(&path, false)).unwrap();
    core.set_recipe_fetch_hook(None);
    core.set_recipe_fetch_batch(None);
    assert_eq!(run.state, RunState::Done);
    assert_eq!(*lock(&seen), [0, 1, 2]);
    assert_eq!(run.in_profile, 3);
    drop(core);
    cleanup(&p);
}

/// A collection's recipe (E1's converter) with a file to download: its MD5 checked, the plugin
/// its archive brings outside the author's list switched on (E2) when the profile is laid out.
#[test]
fn a_collection_file_is_downloaded_and_its_plugins_placed_as_e2_does() {
    use crate::recipes::collection_recipe::{self, Meta};
    let p = fake_instance("recipe-fetch-coll");
    let main = nfile("Main Mod", 860, 8601, "Main");
    let fetched = NFile {
        name: "Fetched Mod",
        mod_id: 861,
        file_id: 8611,
        archive: "Fetched Mod-861-1-0.zip".into(),
        data: zip_bytes(&[("Fetched.esp", esp()), ("Extra.esp", esp())]),
    };
    let server = server(true, &[&fetched]);
    put_download(&p.inst.join("downloads"), &main);
    let coll = json!({
        "info": {"author": "Iskra", "name": "Сеть", "domainName": "skyrimspecialedition", "gameVersions": ["1.6.1170.0"]},
        "mods": [
            {"name": "Main Mod", "version": "1.0", "optional": false, "source": {"type": "nexus", "modId": 860, "fileId": 8601}},
            {"name": "Fetched Mod", "version": "1.0", "optional": false,
             "source": {"type": "nexus", "modId": 861, "fileId": 8611, "fileSize": fetched.data.len(), "md5": md5(&fetched.data)}}
        ],
        "modRules": [],
        "plugins": [{"name": "Skyrim.esm"}, {"name": "Main.esp"}, {"name": "Fetched.esp"}],
        "pluginRules": {"plugins": [], "groups": []}
    });
    let lab = p.base.join("lab");
    let staging = lab.join("staging");
    fs::create_dir_all(&staging).unwrap();
    let meta = Meta {
        domain: "skyrimspecialedition".into(),
        slug: "fetch1".into(),
        revision: 1,
        url: "https://www.nexusmods.com/games/skyrimspecialedition/collections/fetch1".into(),
        adult: false,
        name: "Сеть".into(),
        author: "Iskra".into(),
        game_versions: vec!["1.6.1170.0".into()],
    };
    let conv = collection_recipe::convert(&coll, &meta, &staging, crate::api::CollectionOptional::None, 0).unwrap();
    let path = lab.join("Сеть.dxrecipe");
    collection_recipe::write(&conv, &serde_json::to_vec(&coll).unwrap(), &path, &|| false, &|_| {}).unwrap();
    let target = TestTarget::new("coll");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let plan = core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let acts: Vec<Act> = plan.rows.iter().filter(|r| r.action != Act::Separator).map(|r| r.action).collect();
    assert_eq!(acts, [Act::Install, Act::Download]);
    let run = core.install_recipe(&fopts(&path, false)).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!(run.fetch.as_ref().unwrap().installed, 1);
    let prof = p.inst.join(r"profiles\Сеть");
    assert_eq!(lines(&prof.join("modlist.txt")), ["+Fetched Mod", "+Main Mod", "+Коллекция «Сеть»_separator"]);
    assert_eq!(lines(&prof.join("loadorder.txt")), ["Skyrim.esm", "Main.esp", "Fetched.esp", "Extra.esp"]);
    assert_eq!(lines(&prof.join("plugins.txt")), ["*Main.esp", "*Fetched.esp", "*Extra.esp"]);
    assert_eq!(run.collection.as_ref().unwrap().plugins_enabled, ["Extra.esp"]);
    assert!(prof.join("saves").is_dir(), "E2's own saves stay");
    drop(core);
    cleanup(&p);
}

/// Without `fetch` the install is D2 as before: no download part, nothing asked of Nexus.
#[test]
fn a_plain_install_has_no_download_part() {
    let p = fake_instance("recipe-fetch-plain");
    let a = nfile("Plain A", 870, 8701, "PlainA");
    let path = recipe(&p.base.join("lab"), "Просто", json!([sep_line(), line(&a, "", json!({}))]), &["PlainA.esp"]);
    let (core, _log) = open(&p);
    set_game_version(&core);
    let o = RecipeInstallOptions { path: path.display().to_string(), ..Default::default() };
    core.plan_recipe_install(&o).unwrap();
    let run = core.install_recipe(&o).unwrap();
    assert_eq!((run.state, run.fetch.clone()), (RunState::Done, None));
    assert_eq!(run.left, [RecipeInstallLeft { action: Act::Download, mods: 1 }]);
    assert_eq!(serde_json::to_value(&run).unwrap()["fetch"], Value::Null);
    let j = journal(&p, &run);
    assert!(j.get("fetch").is_none(), "the journal keeps D2's shape");
    assert!(j["steps"].as_array().unwrap().iter().all(|s| s.get("fetched").is_none()));
    assert_eq!(lines(&p.inst.join(r"profiles\Просто\modlist.txt")), [format!("-{SEP}")]);
    drop(core);
    cleanup(&p);
}

/// Premium: a download of the recipe's file the user started (and paused) in «Загрузки» is taken
/// over by the queue but stays the user's: «удалять архивы» never deletes its archive.
#[test]
fn a_download_the_user_started_is_never_the_installs_own() {
    let p = fake_instance("recipe-fetch-theirs");
    let dl = p.inst.join("downloads");
    let mine = nfile_sized("Mine", 880, 8801, "Mine", 200_000);
    let own = nfile("Own", 881, 8811, "Own");
    let server = server(true, &[&mine, &own]);
    server.set(|c| {
        c.cdn_chunk = 8 * 1024;
        c.cdn_delay = Duration::from_millis(40);
    });
    let path = recipe(&p.base.join("lab"), "Чужая загрузка", json!([line(&mine, "", json!({})), line(&own, "", json!({}))]), &["Mine.esp", "Own.esp"]);
    let target = TestTarget::new("theirs");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, true)).unwrap();
    // The user's download of «Mine», paused halfway.
    let m = core.nexus_downloads();
    let users = m
        .enqueue(Enqueue { source: JobSource::Premium, mod_id: 880, file_id: 8801, nxm: None, dir: dl.clone() })
        .unwrap();
    wait_for("bytes of the user's download", 60, || (m.get(&users.id)?.done_bytes > 0).then_some(()));
    m.pause(&users.id).unwrap();
    assert!(m.wait_idle(Duration::from_secs(10)));
    server.set(|c| c.cdn_delay = Duration::ZERO);
    let run = core.install_recipe(&fopts(&path, true)).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    let f = run.fetch.clone().unwrap();
    assert_eq!((f.installed, f.failed.len()), (2, 0));
    // Taken over and finished now: downloaded, not «found in Downloads», and its bytes count.
    assert_eq!(f.from_downloads, 0);
    assert!(f.bytes >= 200_000, "{}", f.bytes);
    assert!(p.mods.join(r"Mine\Mine.esp").is_file() && p.mods.join(r"Own\Own.esp").is_file());
    // The user's job went on (one job of that file); its archive stays, the install's own is deleted.
    let jobs: Vec<String> = m.list().into_iter().filter(|x| x.mod_id == Some(880)).map(|x| x.id).collect();
    assert_eq!(jobs, std::slice::from_ref(&users.id));
    assert!(dl.join(&mine.archive).is_file());
    assert!(!dl.join(&own.archive).exists() && !dl.join(format!("{}.meta", own.archive)).exists());
    let j = journal(&p, &run);
    let jf: Vec<(String, bool, Option<String>)> = j["fetch"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["name"].as_str().unwrap().into(), x["ours"] == true, x["job"].as_str().map(str::to_string)))
        .collect();
    assert_eq!(jf[0], ("Mine".to_string(), false, Some(users.id.clone())));
    assert!(jf[1].1, "{jf:?}");
    drop(core);
    cleanup(&p);
}

/// A free account: the link of a file the user's paused download waits for takes that job over
/// (`enqueue` attaches to it); it stays the user's, so its archive is not deleted.
#[test]
fn a_free_accounts_link_taking_over_the_users_paused_download_keeps_it_theirs() {
    let p = fake_instance("recipe-fetch-free-theirs");
    let dl = p.inst.join("downloads");
    let mine = nfile_sized("Mine", 870, 8701, "Mine", 200_000);
    let own = nfile("Own", 871, 8711, "Own");
    let server = server(false, &[&mine, &own]);
    server.set(|c| {
        c.cdn_chunk = 8 * 1024;
        c.cdn_delay = Duration::from_millis(40);
    });
    let path = recipe(&p.base.join("lab"), "Чужая пауза", json!([line(&mine, "", json!({})), line(&own, "", json!({}))]), &["Mine.esp", "Own.esp"]);
    let target = TestTarget::new("free-theirs");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let urls: Arc<Mutex<Vec<String>>> = Arc::default();
    let u = urls.clone();
    core.set_url_opener(Arc::new(move |url: &str| {
        lock(&u).push(url.to_string());
        Ok(())
    }));
    core.plan_recipe_install(&fopts(&path, true)).unwrap();
    // The user's download of «Mine», paused halfway.
    let m = core.nexus_downloads();
    let users = core.start_nxm_download(&nxm(&mine)).unwrap();
    wait_for("bytes of the user's download", 60, || (m.get(&users.id)?.done_bytes > 0).then_some(()));
    m.pause(&users.id).unwrap();
    assert!(m.wait_idle(Duration::from_secs(10)));
    assert_eq!(m.get(&users.id).unwrap().state, DownloadState::Paused);
    server.set(|c| c.cdn_delay = Duration::ZERO);
    let t = spawn_install(&core, fopts(&path, true));
    // The page of «Mine» opens (the paused job does not come by itself); its link takes it over.
    wait_for("the page of «Mine»", 30, || (lock(&urls).len() == 1).then_some(()));
    let job = core.start_nxm_download(&nxm(&mine)).unwrap();
    assert_eq!(job.id, users.id, "the link takes the user's job over");
    wait_for("the page of «Own»", 60, || (lock(&urls).len() == 2).then_some(()));
    core.start_nxm_download(&nxm(&own)).unwrap();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    let f = run.fetch.clone().unwrap();
    assert_eq!((f.installed, f.failed.len()), (2, 0));
    assert_eq!(f.from_downloads, 0);
    assert!(f.bytes >= 200_000, "{}", f.bytes);
    assert!(p.mods.join(r"Mine\Mine.esp").is_file() && p.mods.join(r"Own\Own.esp").is_file());
    // The user's archive stays; the install's own is deleted.
    assert!(dl.join(&mine.archive).is_file());
    assert!(!dl.join(&own.archive).exists() && !dl.join(format!("{}.meta", own.archive)).exists());
    let j = journal(&p, &run);
    let jf: Vec<(String, bool, Option<String>)> = j["fetch"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["name"].as_str().unwrap().into(), x["ours"] == true, x["job"].as_str().map(str::to_string)))
        .collect();
    assert_eq!(jf[0], ("Mine".to_string(), false, Some(users.id.clone())));
    assert!(jf[1].1, "{jf:?}");
    drop(core);
    cleanup(&p);
}

/// An archive whose size is not the recipe's fails with the reason; the archive stays.
#[test]
fn a_downloaded_archive_of_another_size_fails_with_the_reason() {
    let p = fake_instance("recipe-fetch-size");
    let dl = p.inst.join("downloads");
    let odd = nfile("Odd", 885, 8851, "Odd");
    let fine = nfile("Fine", 886, 8861, "Fine");
    let server = server(true, &[&odd, &fine]);
    let want = odd.data.len() as u64 + 7;
    let path = recipe(&p.base.join("lab"), "Размер", json!([line(&odd, "", json!({"size": want})), line(&fine, "", json!({}))]), &["Odd.esp", "Fine.esp"]);
    let target = TestTarget::new("size");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, true)).unwrap();
    let run = core.install_recipe(&fopts(&path, true)).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    let f = run.fetch.clone().unwrap();
    let reasons: Vec<(&str, &str)> = f.failed.iter().map(|x| (x.name.as_str(), x.reason.as_str())).collect();
    let why = format!(
        "Размер архива «{}» не совпал с рецептом: {} вместо {} — мод не поставлен, архив оставлен в «Загрузках».",
        odd.archive,
        crate::nexus::size_text(odd.data.len() as u64),
        crate::nexus::size_text(want)
    );
    assert_eq!(reasons, [("Odd", why.as_str())]);
    assert_eq!((f.downloaded, f.installed), (2, 1));
    assert!(!p.mods.join("Odd").exists() && p.mods.join(r"Fine\Fine.esp").is_file());
    assert!(dl.join(&odd.archive).is_file(), "the archive of another size stays");
    assert!(run.warnings.contains(&"Не скачано или не поставлено: 1 файл — причины в списке.".to_string()), "{:?}", run.warnings);
    drop(core);
    cleanup(&p);
}

/// A free account: a link Nexus refuses (a stale key) does not fail the file: its page opens
/// again and it waits for «Slow download»; the fresh link then downloads it.
#[test]
fn a_free_accounts_stale_link_opens_the_page_again() {
    let p = fake_instance("recipe-fetch-stale");
    let solo = nfile("Solo", 890, 8901, "Solo");
    let server = server(false, &[&solo]);
    let path = recipe(&p.base.join("lab"), "Устаревшая ссылка", json!([line(&solo, "", json!({}))]), &["Solo.esp"]);
    let target = TestTarget::new("stale");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let urls: Arc<Mutex<Vec<String>>> = Arc::default();
    let u = urls.clone();
    core.set_url_opener(Arc::new(move |url: &str| {
        lock(&u).push(url.to_string());
        Ok(())
    }));
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let t = spawn_install(&core, fopts(&path, false));
    wait_for("the page", 30, || (lock(&urls).len() == 1).then_some(()));
    let stale = format!(
        "nxm://skyrimspecialedition/mods/{}/files/{}?key=stale-key&expires={}&user_id=4242",
        solo.mod_id,
        solo.file_id,
        doryx_nexus::now_secs() + 3600
    );
    core.start_nxm_download(&stale).unwrap();
    let m = core.nexus_downloads();
    wait_for("the refused link", 30, || {
        m.list().iter().any(|j| j.mod_id == Some(890) && j.state == DownloadState::Failed).then_some(())
    });
    wait_for("the page again", 30, || (lock(&urls).len() == 2).then_some(()));
    let opened = lock(&urls).clone();
    assert_eq!(opened[1], opened[0], "the same page again");
    let f = live(&core, &path).fetch.unwrap();
    assert_eq!((f.state, f.failed.len(), f.waiting.map(|w| w.name)), (FState::WaitingClick, 0, Some("Solo".to_string())));
    core.start_nxm_download(&nxm(&solo)).unwrap();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    let f = run.fetch.unwrap();
    assert_eq!((f.installed, f.failed.len(), f.skipped.len()), (1, 0, 0));
    assert!(p.mods.join(r"Solo\Solo.esp").is_file());
    drop(core);
    cleanup(&p);
}

/// A download of the part paused in «Загрузки»: the part stops with the reason and goes on with
/// «Продолжить».
#[test]
fn a_download_paused_in_downloads_stops_the_part() {
    let p = fake_instance("recipe-fetch-paused");
    let slow = nfile_sized("Pausa", 895, 8951, "Pausa", 400_000);
    let server = server(true, &[&slow]);
    server.set(|c| {
        c.cdn_chunk = 8 * 1024;
        c.cdn_delay = Duration::from_millis(40);
    });
    let path = recipe(&p.base.join("lab"), "Пауза", json!([line(&slow, "", json!({}))]), &["Pausa.esp"]);
    let target = TestTarget::new("paused");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let t = spawn_install(&core, fopts(&path, false));
    let m = core.nexus_downloads();
    let id = wait_for("bytes of the download", 60, || {
        m.list().into_iter().find(|j| j.mod_id == Some(895) && j.done_bytes > 0).map(|j| j.id)
    });
    m.pause(&id).unwrap();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    assert!(run.can_resume);
    assert_eq!(run.warnings, [STOPPED_NOTE.to_string(), paused_in_downloads("Pausa")]);
    assert_eq!(
        paused_in_downloads("Pausa"),
        "Загрузка «Pausa» на паузе в «Загрузках» — продолжите её там и нажмите «Продолжить» здесь."
    );
    assert_eq!(run.fetch.as_ref().unwrap().state, FState::Stopped);
    server.set(|c| c.cdn_delay = Duration::ZERO);
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    assert_eq!(done.fetch.unwrap().installed, 1);
    assert!(p.mods.join(r"Pausa\Pausa.esp").is_file());
    drop(core);
    cleanup(&p);
}

/// The download servers failing (no connection) or the key refused stop the part with the reason.
#[test]
fn a_lost_connection_or_a_revoked_key_stops_the_part_with_the_reason() {
    let p = fake_instance("recipe-fetch-net");
    let a = nfile("Net A", 896, 8961, "NetA");
    let b = nfile("Key B", 897, 8971, "KeyB");
    let server = server(true, &[&a, &b]);
    let net = recipe(&p.base.join("lab"), "Сеть", json!([line(&a, "", json!({}))]), &["NetA.esp"]);
    let key = recipe(&p.base.join("lab"), "Ключ", json!([line(&b, "", json!({}))]), &["KeyB.esp"]);
    let target = TestTarget::new("net");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    // The download server answers 503.
    server.set(|c| c.failing_mirrors = 1);
    core.plan_recipe_install(&fopts(&net, false)).unwrap();
    let run = core.install_recipe(&fopts(&net, false)).unwrap();
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    assert!(run.can_resume);
    assert_eq!(run.warnings, [STOPPED_NOTE.to_string(), doryx_nexus::NexusError::Server(503).to_string()]);
    let f = run.fetch.unwrap();
    assert_eq!((f.state, f.failed.len()), (FState::Stopped, 0));
    server.set(|c| c.failing_mirrors = 0);
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    assert_eq!(done.fetch.unwrap().installed, 1);
    // The key revoked on Nexus while DXMod still knows the account.
    core.plan_recipe_install(&fopts(&key, false)).unwrap();
    server.set(|c| c.api_key = "revoked-key".into());
    let run = core.install_recipe(&fopts(&key, false)).unwrap();
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    assert!(run.can_resume);
    assert_eq!(run.warnings, [STOPPED_NOTE.to_string(), doryx_nexus::NexusError::InvalidKey.to_string()]);
    let f = run.fetch.unwrap();
    assert_eq!((f.state, f.failed.len()), (FState::Stopped, 0));
    assert!(!p.mods.join("Key B").exists());
    drop(core);
    cleanup(&p);
}

/// A cut after the last step of a file (its folder made, the file still «downloaded» in the
/// journal): «Продолжить» counts it installed and deletes its own archive as asked.
#[test]
fn a_cut_after_the_last_step_settles_the_file_and_its_own_archive() {
    let p = fake_instance("recipe-fetch-settle");
    let dl = p.inst.join("downloads");
    let a = nfile("Ss", 898, 8981, "Ss");
    let b = nfile("Tt", 899, 8991, "Tt");
    let server = server(true, &[&a, &b]);
    let path = recipe(&p.base.join("lab"), "Обрыв после шага", json!([line(&a, "", json!({})), line(&b, "", json!({}))]), &["Ss.esp", "Tt.esp"]);
    let target = TestTarget::new("settle");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, true)).unwrap();
    let weak = Arc::downgrade(&core);
    core.set_recipe_fetch_hook(Some(Arc::new(move |_| {
        if let Some(c) = weak.upgrade() {
            c.stop_recipe_install();
        }
    })));
    let run = core.install_recipe(&fopts(&path, true)).unwrap();
    core.set_recipe_fetch_hook(None);
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    let first = core.recipe_staged();
    assert_eq!(first.len(), 1, "{first:?}");
    let x = if first[0] == "Ss" { &a } else { &b };
    // The cut came before the file was marked installed and its archive deleted.
    put_download(&dl, x);
    let jpath = p.inst.join(r"dxmod\recipes").join(&run.id).join(JOURNAL);
    let mut j: Value = serde_json::from_slice(&fs::read(&jpath).unwrap()).unwrap();
    for f in j["fetch"]["files"].as_array_mut().unwrap() {
        if f["name"] == x.name {
            assert_eq!((f["state"].as_str(), f["ours"].as_bool()), (Some("installed"), Some(true)));
            f["state"] = "downloaded".into();
            f["placed"] = false.into();
        }
    }
    fs::write(&jpath, serde_json::to_vec_pretty(&j).unwrap()).unwrap();
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    assert_eq!(done.fetch.unwrap().installed, 2);
    let mut staged = core.recipe_staged();
    staged.sort();
    assert_eq!(staged, ["Ss", "Tt"], "the settled file is not installed again");
    assert!(!dl.join(&x.archive).exists() && !dl.join(format!("{}.meta", x.archive)).exists(), "{:?}", names(&dl));
    let j: Value = serde_json::from_slice(&fs::read(&jpath).unwrap()).unwrap();
    assert!(j["fetch"]["files"].as_array().unwrap().iter().all(|f| f["state"] == "installed"), "{}", j["fetch"]);
    drop(core);
    cleanup(&p);
}

// ------------------------------------------------------------------- E4: newer files (policies)

/// A file of a mod with an archive of its own (several files of one mod in Downloads): its
/// `<plugin>.esp` and `textures/<file id>.dds` (tells which file was installed); `pad` bytes more
/// make a slow download.
fn vfile(name: &'static str, mod_id: i64, file_id: i64, plugin: &str, pad: usize) -> NFile {
    let mut files = vec![(format!("{plugin}.esp"), esp()), (format!("textures/{file_id}.dds"), format!("{name} {file_id}").into_bytes())];
    if pad > 0 {
        files.push(("textures/big.bin".to_string(), (0..pad).map(|i| (i * 7919 % 251) as u8).collect()));
    }
    let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
    NFile {
        name,
        mod_id,
        file_id,
        archive: format!("{name}-{file_id}.zip"),
        data: zip_bytes(&refs),
    }
}

/// `f` on the mock with its version and category (1 main, 4 old version, 7 archived).
fn add_v(s: &MockServer, f: &NFile, version: &str, category: i64) {
    s.add_mod(MockMod {
        mod_id: f.mod_id,
        name: f.name.into(),
        version: version.into(),
        category_id: 1,
        author: "Mock Author".into(),
        summary: "Mock".into(),
    });
    s.add_file(MockFile {
        mod_id: f.mod_id,
        file_id: f.file_id,
        name: format!("{} {version}", f.name),
        file_name: f.archive.clone(),
        version: version.into(),
        category_id: category,
        data: f.data.clone(),
    });
}

/// A collection's mod of the Nexus file `f` with the policy and the version.
fn cmod(f: &NFile, policy: &str, version: &str, extra: Value) -> Value {
    let mut m = json!({"name": f.name, "version": version, "optional": false,
        "source": {"type": "nexus", "modId": f.mod_id, "fileId": f.file_id, "fileSize": f.data.len(), "updatePolicy": policy}});
    if let Value::Object(e) = extra {
        for (k, v) in e {
            m[k] = v;
        }
    }
    m
}

/// A collection's recipe (E1's converter) of `mods` with the plugins `plugins`.
fn coll_recipe(lab: &Path, name: &str, mods: Value, plugins: &[&str]) -> PathBuf {
    use crate::recipes::collection_recipe::{self, Meta};
    let mut list = vec![json!({"name": "Skyrim.esm"})];
    list.extend(plugins.iter().map(|p| json!({"name": p})));
    let coll = json!({
        "info": {"author": "Iskra", "name": name, "domainName": "skyrimspecialedition", "gameVersions": ["1.6.1170.0"]},
        "mods": mods, "modRules": [], "plugins": list, "pluginRules": {"plugins": [], "groups": []}
    });
    let staging = lab.join("staging");
    fs::create_dir_all(&staging).unwrap();
    let meta = Meta {
        domain: "skyrimspecialedition".into(),
        slug: "e4fetch".into(),
        revision: 1,
        url: "https://www.nexusmods.com/games/skyrimspecialedition/collections/e4fetch".into(),
        adult: false,
        name: name.into(),
        author: "Iskra".into(),
        game_versions: vec!["1.6.1170.0".into()],
    };
    let conv = collection_recipe::convert(&coll, &meta, &staging, crate::api::CollectionOptional::None, 0).unwrap();
    let path = lab.join(format!("{name}.dxrecipe"));
    collection_recipe::write(&conv, &serde_json::to_vec(&coll).unwrap(), &path, &|| false, &|_| {}).unwrap();
    path
}

/// `collection.newer` of a run: (mod, policy, from version, to version, file id).
type Newer = (String, String, Option<String>, Option<String>, i64);

fn newer_of(run: &RecipeInstallRun) -> Vec<Newer> {
    run.collection
        .as_ref()
        .and_then(|c| c.newer.clone())
        .unwrap_or_default()
        .into_iter()
        .map(|n| (n.mod_name, n.policy, n.from_version, n.to_version, n.file_id))
        .collect()
}

fn n(m: &str, policy: &str, from: &str, to: &str, file: i64) -> Newer {
    (m.into(), policy.into(), Some(from.into()), Some(to.into()), file)
}

/// «latest» (Premium): the newest of each update chain — two steps, three steps over a removed
/// file, a circle — with one `files.json` per mod kept in the journal (a stop and «Продолжить»
/// ask nothing again); the recipe's own archive in Downloads taken as it is; a list Nexus refuses:
/// the recipe's file. The newer file: no MD5 check (the recipe's is of the old one), the author's
/// patches skipped, `collection.newer` with both versions.
#[test]
fn latest_takes_the_newest_of_the_update_chain_once_per_mod() {
    let p = fake_instance("e4-latest");
    let c1 = vfile("Chain", 950, 9501, "Chain", 0);
    let c2 = vfile("Chain", 950, 9502, "Chain", 0);
    let c3 = vfile("Chain", 950, 9503, "Chain", 400_000);
    let r1 = vfile("Circle", 951, 9511, "Circle", 0);
    let r2 = vfile("Circle", 951, 9512, "Circle", 0);
    let r3 = vfile("Circle", 951, 9513, "Circle", 0);
    let t1 = vfile("Three", 952, 9521, "Three", 0);
    let t3 = vfile("Three", 952, 9523, "Three", 0);
    let t4 = vfile("Three", 952, 9524, "Three", 0);
    let h1 = vfile("Here", 953, 9531, "Here", 0);
    let h2 = vfile("Here", 953, 9532, "Here", 0);
    let f1 = vfile("Fails", 954, 9541, "Fails", 0);
    let f2 = vfile("Fails", 954, 9542, "Fails", 0);
    let server = server(true, &[]);
    for (f, v, cat) in [
        (&c1, "1.0", 4),
        (&c2, "1.1", 4),
        (&c3, "1.2", 1),
        (&r1, "1.0", 1),
        (&r2, "2.0", 1),
        (&r3, "3.0", 1),
        (&t1, "1.0", 4),
        (&t3, "1.2", 4),
        (&t4, "1.3", 1),
        (&h1, "1.0", 4),
        (&h2, "2.0", 1),
        (&f1, "1.0", 4),
        (&f2, "2.0", 1),
    ] {
        add_v(&server, f, v, cat);
    }
    server.set(|c| {
        c.cdn_chunk = 8 * 1024;
        c.cdn_delay = Duration::from_millis(30);
        // Chain 9501 → 9502 → 9503; a circle; 9522 removed from the page; Here and Fails linked too.
        c.file_updates = vec![
            (950, 9501, 9502),
            (950, 9502, 9503),
            (951, 9511, 9512),
            (951, 9512, 9513),
            (951, 9513, 9511),
            (952, 9521, 9522),
            (952, 9522, 9523),
            (952, 9523, 9524),
            (953, 9531, 9532),
            (954, 9541, 9542),
        ];
        c.files_status.insert(954, 403);
    });
    put_download(&p.inst.join("downloads"), &h1);
    let lab = p.base.join("lab");
    let path = coll_recipe(
        &lab,
        "Новее",
        json!([
            // The recipe's MD5 is of the old file; a patch of the old file.
            cmod(&c1, "latest", "1.0", json!({"source": {"type": "nexus", "modId": 950, "fileId": 9501, "fileSize": c1.data.len(),
                "updatePolicy": "latest", "md5": md5(&c1.data)}, "patches": {"Chain.esp": "00000000"}})),
            cmod(&r1, "latest", "1.0", json!({})),
            cmod(&t1, "latest", "1.0", json!({})),
            cmod(&h1, "latest", "1.0", json!({})),
            cmod(&f1, "latest", "1.0", json!({}))
        ]),
        &["Chain.esp", "Circle.esp", "Three.esp", "Here.esp", "Fails.esp"],
    );
    let target = TestTarget::new("e4-latest");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let plan = core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let act = |n: &str| plan.rows.iter().find(|r| r.name == n).unwrap().action;
    assert_eq!((act("Chain"), act("Here"), act("Fails")), (Act::Download, Act::Install, Act::Download));
    let pc = plan.collection.clone().unwrap();
    assert_eq!(
        pc.newer,
        Some(crate::api::RecipePlanNewer { latest: vec!["Chain".into(), "Circle".into(), "Three".into(), "Fails".into()], prefer: vec![] })
    );
    assert_eq!(pc.patches.as_ref().map(|x| x.mods.clone()), Some(vec!["Chain".to_string()]));
    // No request of Nexus while planning.
    assert_eq!(server.count("/files.json"), 0);

    // A stop while the newest «Chain» downloads; «Продолжить» goes on without asking again.
    let t = spawn_install(&core, fopts(&path, false));
    wait_for("bytes of the newest Chain", 60, || {
        let r = core.get_recipe_install(&path.display().to_string()).ok()??;
        let f = r.fetch?;
        (f.state == FState::Downloading && f.bytes > 0).then_some(())
    });
    core.stop_recipe_install();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    let j = journal(&p, &run);
    let listed: BTreeSet<i64> = j["fetch"]["modFiles"].as_array().unwrap().iter().map(|m| m["modId"].as_i64().unwrap()).collect();
    assert_eq!(listed, [950, 951, 952].into_iter().collect(), "the answers kept (the refused one not)");
    let chain = j["fetch"]["files"].as_array().unwrap().iter().find(|x| x["name"] == "Chain").unwrap().clone();
    assert_eq!((chain["fileId"].as_i64(), chain["policy"].as_str(), chain["md5"].clone()), (Some(9503), Some("latest"), Value::Null));
    assert_eq!(chain["newer"], json!({"fromFileId": 9501, "fromVersion": "1.0", "toVersion": "1.2"}));
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    for m in [950, 951, 952, 954] {
        assert_eq!(server.count(&format!("mods/{m}/files.json")), 1, "mod {m}: one request");
    }
    assert_eq!(server.count("mods/953/files.json"), 0, "the archive in Downloads is taken as it is");
    for old in [9501, 9502, 9511, 9512, 9521, 9542] {
        assert_eq!(server.count(&format!("files/{old}/download_link.json")), 0, "file {old}");
    }
    assert_eq!(server.count("files/9541/download_link.json"), 1, "a refused list: the recipe's file");
    assert_eq!(
        newer_of(&done),
        [n("Chain", "latest", "1.0", "1.2", 9503), n("Circle", "latest", "1.0", "3.0", 9513), n("Three", "latest", "1.0", "1.3", 9524)]
    );
    let f = done.fetch.clone().unwrap();
    assert!(f.failed.is_empty(), "{:?}", f.failed);
    assert_eq!((f.total, f.installed, f.from_downloads), (4, 4, 0));
    for (m, id) in [("Chain", 9503), ("Circle", 9513), ("Three", 9524), ("Here", 9531), ("Fails", 9541)] {
        assert!(p.mods.join(m).join(format!(r"textures\{id}.dds")).is_file(), "{m}: file {id}");
    }
    let meta = fs::read_to_string(p.mods.join(r"Chain\meta.ini")).unwrap().to_lowercase();
    assert!(meta.contains("fileid=9503") || meta.contains("9503"), "{meta}");
    // The author's patch of the old file: skipped.
    let pt = done.collection.clone().unwrap().patches.unwrap();
    assert_eq!((pt.applied, pt.failed.len()), (0, 0));
    assert_eq!(
        pt.skipped,
        [crate::api::RecipeRunPatchFile { mod_name: "Chain".into(), file: "Chain.esp".into(), reason: "файл новее того, что правил автор — оставлен как есть".into() }]
    );
    let rv = serde_json::to_value(&done).unwrap();
    assert_eq!(
        rv["collection"]["newer"][0],
        json!({"mod": "Chain", "policy": "latest", "fromVersion": "1.0", "toVersion": "1.2", "fileId": 9503})
    );
    drop(core);
    cleanup(&p);
}

/// «prefer» (Premium): an archived file → the newest at once; an old version (OLD_VERSION) → the
/// recipe's file; a file the page no longer lists → the newest; a refused one (410) → the newest
/// once; a refused one without a newer file fails with the reason.
#[test]
fn prefer_takes_the_newest_only_for_an_archived_gone_or_refused_file() {
    let p = fake_instance("e4-prefer");
    let a1 = vfile("Archived", 960, 9601, "Archived", 0);
    let a2 = vfile("Archived", 960, 9602, "Archived", 0);
    let o1 = vfile("Old", 961, 9611, "Old", 0);
    let o2 = vfile("Old", 961, 9612, "Old", 0);
    let g1 = vfile("Gone", 962, 9621, "Gone", 0);
    let g2 = vfile("Gone", 962, 9622, "Gone", 0);
    let x1 = vfile("Refused", 963, 9631, "Refused", 0);
    let x2 = vfile("Refused", 963, 9632, "Refused", 0);
    let h1 = vfile("Hidden", 964, 9641, "Hidden", 0);
    let server = server(true, &[]);
    for (f, v, cat) in [(&a1, "1.0", 7), (&a2, "2.0", 1), (&o1, "1.0", 4), (&o2, "2.0", 1), (&g2, "2.0", 1), (&x1, "1.0", 1), (&x2, "2.0", 1), (&h1, "1.0", 1)] {
        add_v(&server, f, v, cat);
    }
    server.set(|c| {
        c.file_updates = vec![(960, 9601, 9602), (961, 9611, 9612), (962, 9621, 9622), (963, 9631, 9632)];
        c.refused_files.insert(9631, 410);
        c.refused_files.insert(9641, 404);
    });
    let path = coll_recipe(
        &p.base.join("lab"),
        "Предпочтение",
        json!([cmod(&a1, "prefer", "1.0", json!({})), cmod(&o1, "prefer", "1.0", json!({})), cmod(&g1, "prefer", "1.0", json!({})),
               cmod(&x1, "prefer", "1.0", json!({})), cmod(&h1, "prefer", "1.0", json!({}))]),
        &["Archived.esp", "Old.esp", "Gone.esp", "Refused.esp", "Hidden.esp"],
    );
    let target = TestTarget::new("e4-prefer");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let plan = core.plan_recipe_install(&fopts(&path, false)).unwrap();
    assert_eq!(
        plan.collection.clone().unwrap().newer,
        Some(crate::api::RecipePlanNewer {
            latest: vec![],
            prefer: vec!["Archived".into(), "Old".into(), "Gone".into(), "Refused".into(), "Hidden".into()]
        })
    );
    let run = core.install_recipe(&fopts(&path, false)).unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!(
        newer_of(&run),
        [n("Archived", "prefer", "1.0", "2.0", 9602), n("Gone", "prefer", "1.0", "2.0", 9622), n("Refused", "prefer", "1.0", "2.0", 9632)]
    );
    for (m, id) in [("Archived", 9602), ("Old", 9611), ("Gone", 9622), ("Refused", 9632)] {
        assert!(p.mods.join(m).join(format!(r"textures\{id}.dds")).is_file(), "{m}: file {id}");
    }
    let f = run.fetch.clone().unwrap();
    let reasons: Vec<(&str, &str)> = f.failed.iter().map(|x| (x.name.as_str(), x.reason.as_str())).collect();
    assert_eq!(reasons, [("Hidden", "На Nexus Mods не найден файл 9641 мода 964 (404): он удалён, скрыт автором или номер неверный.")]);
    // Each refused file asked once; each mod's list once.
    for (id, times) in [(9601, 0), (9602, 1), (9611, 1), (9612, 0), (9631, 1), (9632, 1), (9641, 1)] {
        assert_eq!(server.count(&format!("files/{id}/download_link.json")), times, "file {id}");
    }
    for m in 960..=964 {
        assert_eq!(server.count(&format!("mods/{m}/files.json")), 1, "mod {m}");
    }
    let j = journal(&p, &run);
    let jf = |name: &str| j["fetch"]["files"].as_array().unwrap().iter().find(|x| x["name"] == name).unwrap().clone();
    assert_eq!((jf("Refused")["fellBack"].clone(), jf("Hidden")["fellBack"].clone()), (json!(true), json!(true)));
    assert!(jf("Archived").get("fellBack").is_none() && jf("Old").get("newer").is_none());
    drop(core);
    cleanup(&p);
}

/// A free account: the page opened is the newer file's, its link moves the part on.
#[test]
fn a_free_account_opens_the_page_of_the_newer_file() {
    let p = fake_instance("e4-free");
    let v1 = vfile("Free", 970, 9701, "Free", 0);
    let v2 = vfile("Free", 970, 9702, "Free", 0);
    let server = server(false, &[]);
    add_v(&server, &v1, "1.0", 4);
    add_v(&server, &v2, "1.5", 1);
    server.set(|c| c.file_updates = vec![(970, 9701, 9702)]);
    let path = coll_recipe(&p.base.join("lab"), "Бесплатно новее", json!([cmod(&v1, "latest", "1.0", json!({}))]), &["Free.esp"]);
    let target = TestTarget::new("e4-free");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    let urls: Arc<Mutex<Vec<String>>> = Arc::default();
    let u = urls.clone();
    core.set_url_opener(Arc::new(move |url: &str| {
        lock(&u).push(url.to_string());
        Ok(())
    }));
    core.plan_recipe_install(&fopts(&path, false)).unwrap();
    let t = spawn_install(&core, fopts(&path, false));
    wait_for("the page", 30, || (lock(&urls).len() == 1).then_some(()));
    assert_eq!(lock(&urls)[0], "https://www.nexusmods.com/skyrimspecialedition/mods/970?tab=files&file_id=9702&nmm=1");
    let w = live(&core, &path).fetch.unwrap().waiting.unwrap();
    assert_eq!((w.mod_id, w.file_id), (970, 9702));
    core.start_nxm_download(&nxm(&v2)).unwrap();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Done, "{:?}", run.warnings);
    assert_eq!(newer_of(&run), [n("Free", "latest", "1.0", "1.5", 9702)]);
    assert!(p.mods.join(r"Free\textures\9702.dds").is_file());
    drop(core);
    cleanup(&p);
}

/// «latest»: a `files.json` that failed for a while (503) leaves the policy open — the recipe's
/// file meanwhile, the list asked once in this run and again after «Продолжить» (then the newer
/// file); a mod Nexus does not have (404) settles it for good: the recipe's file, never asked again.
#[test]
fn a_list_that_failed_for_a_while_is_asked_again_on_resume() {
    let p = fake_instance("e4-list-again");
    let slow: Vec<NFile> = [("SlowA", 980), ("SlowB", 981), ("SlowC", 982)]
        .into_iter()
        .map(|(name, m)| vfile(name, m, m * 10 + 1, name, 400_000))
        .collect();
    let l1 = vfile("Later", 983, 9831, "Later", 0);
    let l2 = vfile("Later", 983, 9832, "Later", 0);
    let g1 = vfile("GoneList", 984, 9841, "GoneList", 0);
    let g2 = vfile("GoneList", 984, 9842, "GoneList", 0);
    let server = server(true, &[]);
    for f in &slow {
        add_v(&server, f, "1.0", 1);
    }
    for (f, v, cat) in [(&l1, "1.0", 4), (&l2, "2.0", 1), (&g1, "1.0", 4), (&g2, "2.0", 1)] {
        add_v(&server, f, v, cat);
    }
    server.set(|c| {
        c.cdn_chunk = 8 * 1024;
        c.cdn_delay = Duration::from_millis(30);
        c.file_updates = vec![(983, 9831, 9832), (984, 9841, 9842)];
        c.files_status.insert(983, 503);
        c.files_status.insert(984, 404);
    });
    let mut mods: Vec<Value> = slow.iter().map(|f| cmod(f, "exact", "1.0", json!({}))).collect();
    mods.push(cmod(&l1, "latest", "1.0", json!({})));
    mods.push(cmod(&g1, "latest", "1.0", json!({})));
    let path = coll_recipe(
        &p.base.join("lab"),
        "Список позже",
        Value::Array(mods),
        &["SlowA.esp", "SlowB.esp", "SlowC.esp", "Later.esp", "GoneList.esp"],
    );
    let target = TestTarget::new("e4-list-again");
    let (core, _log) = open(&p);
    set_game_version(&core);
    connect(&core, &server, &target);
    core.plan_recipe_install(&fopts(&path, false)).unwrap();

    // A stop while the slow files download («Later» and «GoneList» still queued).
    let t = spawn_install(&core, fopts(&path, false));
    wait_for("bytes of a slow file", 60, || {
        let r = core.get_recipe_install(&path.display().to_string()).ok()??;
        let f = r.fetch?;
        (f.state == FState::Downloading && f.bytes > 0).then_some(())
    });
    core.stop_recipe_install();
    let run = t.join().unwrap();
    assert_eq!(run.state, RunState::Stopped, "{:?}", run.warnings);
    let (later_asked, gone_asked) = (server.count("mods/983/files.json"), server.count("mods/984/files.json"));
    assert_eq!((later_asked, gone_asked), (1, 1), "each list asked once in a run, no loop");
    let j = journal(&p, &run);
    let jf = |name: &str| j["fetch"]["files"].as_array().unwrap().iter().find(|x| x["name"] == name).unwrap().clone();
    let (later, gone) = (jf("Later"), jf("GoneList"));
    assert_eq!((later["state"].as_str(), later["fileId"].as_i64()), (Some("queued"), Some(9831)), "{later}");
    assert!(later.get("resolved").is_none() && later.get("newer").is_none(), "a failure that may pass: open, {later}");
    assert_eq!((gone["resolved"].clone(), gone["fileId"].as_i64()), (json!(true), Some(9841)), "{gone}");

    // Nexus answers again: «Продолжить» asks the list once more and takes the newer file.
    server.set(|c| {
        c.files_status.clear();
    });
    let done = core.resume_recipe_install(&run.id).unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.warnings);
    assert_eq!(server.count("mods/983/files.json"), later_asked + 1, "asked again once");
    assert_eq!(server.count("mods/984/files.json"), gone_asked, "a 404 is not asked again");
    assert_eq!(newer_of(&done), [n("Later", "latest", "1.0", "2.0", 9832)]);
    assert!(p.mods.join(r"Later\textures\9832.dds").is_file());
    assert!(p.mods.join(r"GoneList\textures\9841.dds").is_file());
    assert_eq!(server.count("files/9831/download_link.json"), 0);
    let f = done.fetch.clone().unwrap();
    assert!(f.failed.is_empty(), "{:?}", f.failed);
    drop(core);
    cleanup(&p);
}
