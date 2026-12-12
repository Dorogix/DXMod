//! Client and download manager against the loopback mock ([`crate::mock`]): no real network,
//! no real key, files under the system temp folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::client::{ClientConfig, NexusClient, ResolveRequest, is_loopback_url};
use crate::manager::{DownloadManager, Enqueue, JOBS_FILE, Listener, ManagerConfig, partial_of};
use crate::mock::{MockConfig, MockFile, MockMod, MockServer};
use crate::nxm::{NxmKey, NxmLink};
use crate::types::{DownloadJob, DownloadState, JobSource};
use crate::updates::{Budget, InstalledMod, check};
use crate::{ApiKey, NexusError};

const KEY: &str = "mock-api-key-0001";

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dxmod-nexus-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Deterministic, incompressible-looking bytes.
fn payload(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x & 0xff) as u8
        })
        .collect()
}

fn server(cfg: MockConfig) -> MockServer {
    let s = MockServer::start(cfg);
    s.add_mod(MockMod {
        mod_id: 266,
        name: "Mock &amp; Roads".into(),
        version: "2.2.8".into(),
        category_id: 51,
        author: "Mock Author".into(),
        summary: "[b]Roads[/b] for tests".into(),
    });
    s
}

fn add_file(s: &MockServer, file_id: i64, file_name: &str, version: &str, len: usize) -> Vec<u8> {
    let data = payload(len, file_id as u32);
    s.add_file(MockFile {
        mod_id: 266,
        file_id,
        name: format!("Main file {file_id}"),
        file_name: file_name.into(),
        version: version.into(),
        category_id: 1,
        data: data.clone(),
    });
    data
}

fn client(s: &MockServer, key: &str) -> Arc<NexusClient> {
    Arc::new(NexusClient::new(
        ClientConfig {
            api_base: s.api_base.clone(),
            app_version: "0.1.0-test".into(),
        },
        ApiKey::parse(key).unwrap(),
    ))
}

#[derive(Default)]
struct Recorder {
    events: Mutex<Vec<Vec<DownloadJob>>>,
    changed: AtomicUsize,
}

impl Listener for Recorder {
    fn jobs(&self, jobs: &[DownloadJob]) {
        self.events.lock().unwrap().push(jobs.to_vec());
    }
    fn downloads_changed(&self) {
        self.changed.fetch_add(1, Ordering::SeqCst);
    }
}

fn manager(s: &MockServer, data: &Path) -> (Arc<DownloadManager>, Arc<Recorder>) {
    let rec = Arc::new(Recorder::default());
    let m = DownloadManager::new(
        ManagerConfig::new(data.to_path_buf(), "DXMod/test (Windows)".into()),
        client(s, KEY),
        rec.clone(),
    );
    (m, rec)
}

fn nxm_key(s: &MockServer) -> NxmKey {
    let _ = s;
    NxmKey {
        key: "mock-nxm-key".into(),
        expires: crate::now_secs() + 3600,
        user_id: Some(4242),
    }
}

fn enqueue(m: &Arc<DownloadManager>, s: &MockServer, file_id: i64, dir: &Path) -> DownloadJob {
    m.enqueue(Enqueue {
        source: JobSource::Nxm,
        mod_id: 266,
        file_id,
        nxm: Some(nxm_key(s)),
        dir: dir.to_path_buf(),
    })
    .unwrap()
}

fn wait_for(m: &DownloadManager, id: &str, what: &str, f: impl Fn(&DownloadJob) -> bool) -> DownloadJob {
    let start = Instant::now();
    loop {
        let j = m.get(id).expect("job exists");
        if f(&j) {
            return j;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "timeout waiting for {what}: {j:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// API v2: the requirements of a mod's page through one GraphQL POST with the key; an unknown
/// mod is «not found»; a wrong key is refused like v1.
#[test]
fn mod_requirements_through_graphql() {
    let s = server(MockConfig::default());
    s.set_requirements(266, &[(13048, "PapyrusUtil SE", "required"), (0, "OSL Aroused", "LoversLab")]);
    let c = client(&s, KEY);
    let r = c.mod_requirements(266).unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!((r[0].mod_id, r[0].mod_name.as_str(), r[0].game_id, r[0].external), (Some(13048), "PapyrusUtil SE", Some(1704), false));
    assert!(r[1].external && r[1].mod_id.is_none() && r[1].url.as_deref().is_some_and(|u| u.contains("loverslab.com")));
    let log = s.requests();
    let g: Vec<_> = log.iter().filter(|q| q.path == "/v2/graphql").collect();
    assert_eq!(g.len(), 1);
    assert!(g[0].had_api_key && g[0].status == 200);
    assert!(matches!(c.mod_requirements(999), Err(NexusError::NotFound(_))));
    assert!(matches!(client(&s, "wrong-key-0002").mod_requirements(266), Err(NexusError::InvalidKey)));
    // A mod without requirements: an empty list.
    s.add_mod(MockMod { mod_id: 300, name: "Lonely".into(), version: "1".into(), category_id: 1, author: "A".into(), summary: String::new() });
    assert!(c.mod_requirements(300).unwrap().is_empty());
}

#[test]
fn validate_premium_free_errors_and_rate_headers() {
    let s = server(MockConfig::default());
    add_file(&s, 1000, "Mock Roads-266-2-2-8.7z", "2.2.8", 10);
    let c = client(&s, KEY);
    let u = c.validate().unwrap();
    assert_eq!((u.user_id, u.name.as_str(), u.is_premium), (4242, "MockUser", false));
    let r = c.rate_limits();
    assert_eq!(r.daily_remaining, Some(18_999));
    assert_eq!(r.hourly_remaining, Some(479));
    // Free account: no direct download, a wrong nxm key is refused, an expired one too.
    assert_eq!(c.download_links(266, 1000, None).unwrap_err(), NexusError::PremiumOnly);
    assert_eq!(c.download_links(266, 1000, None).unwrap_err().to_string(), crate::error::PREMIUM_ONLY);
    let wrong = NxmKey { key: "other".into(), expires: crate::now_secs() + 60, user_id: None };
    assert_eq!(c.download_links(266, 1000, Some(&wrong)).unwrap_err(), NexusError::LinkRejected);
    let old = NxmKey { key: "mock-nxm-key".into(), expires: 10, user_id: None };
    assert_eq!(c.download_links(266, 1000, Some(&old)).unwrap_err(), NexusError::LinkExpired);
    assert_eq!(c.download_links(266, 1000, Some(&nxm_key(&s))).unwrap().len(), 1);
    // Premium: direct links.
    s.set(|c| c.premium = true);
    assert!(c.validate().unwrap().is_premium);
    assert_eq!(c.download_links(266, 1000, None).unwrap().len(), 1);
    // Wrong key and 429.
    assert_eq!(client(&s, "wrong-key-123").validate().unwrap_err(), NexusError::InvalidKey);
    s.set(|c| {
        c.rate_limited = true;
        c.retry_after = Some(150);
    });
    let e = c.validate().unwrap_err();
    assert_eq!(e, NexusError::RateLimited(Some(150)));
    assert!(e.to_string().ends_with("Попробуйте снова через 3 мин."), "{e}");
    // The client now waits: the next call does not even reach Nexus (no tight retry loop).
    s.set(|c| c.rate_limited = false);
    let asked = s.requests().len();
    match c.mod_raw(266) {
        Err(NexusError::RateLimited(Some(w))) => assert!((140..=150).contains(&w), "{w}"),
        other => panic!("still paused: {other:?}"),
    }
    assert_eq!(s.requests().len(), asked);
    assert!(c.paused_for(crate::now_secs()).is_some());
    // A 429 without Retry-After or reset headers: the generic text, a short pause.
    let c2 = client(&s, KEY);
    s.set(|c| {
        c.rate_limited = true;
        c.retry_after = None;
    });
    let e = c2.validate().unwrap_err();
    assert_eq!(e, NexusError::RateLimited(None));
    assert!(e.to_string().contains("лимит восстанавливается каждый час"), "{e}");
    assert!(c2.paused_for(crate::now_secs()).is_some_and(|w| w <= 60));
    // Mod browser data: entities decoded, BBCode stripped (a new client: no pause).
    s.set(|c| c.rate_limited = false);
    let c = client(&s, KEY);
    let info = c.mod_with_files(266).unwrap();
    assert_eq!(info.name, "Mock & Roads");
    assert_eq!(info.summary, "Roads for tests");
    assert_eq!(info.files[0].category, "main");
    assert_eq!(info.files[0].description, "Main file 1000 for tests");
    assert!(matches!(c.mod_raw(9), Err(NexusError::NotFound(_))));
    // The key went only to the API, never to anything else.
    assert!(s.requests().iter().all(|r| r.path.starts_with("/v1/") && r.had_api_key));
    assert!(is_loopback_url(&s.api_base));
    assert!(!is_loopback_url("https://api.nexusmods.com/v1"));
    assert!(!is_loopback_url("http://127.0.0.1.evil.example/v1"));
    assert!(!is_loopback_url("http://127.0.0.1:1@evil.example/v1"));
    assert!(!is_loopback_url("http://[::1]@evil.example/v1"));
}

fn nxm_enqueue(m: &Arc<DownloadManager>, file_id: i64, dir: &Path) -> crate::Result<DownloadJob> {
    let link = NxmLink::parse(
        &format!(
            "nxm://skyrimspecialedition/mods/266/files/{file_id}?key=mock-nxm-key&expires=9999999999&user_id=4242"
        ),
        crate::now_secs(),
    )
    .unwrap();
    m.enqueue(Enqueue {
        source: JobSource::Nxm,
        mod_id: link.mod_id,
        file_id: link.file_id,
        nxm: link.key,
        dir: dir.to_path_buf(),
    })
}

const ALREADY: &str = "Этот файл уже скачан: «Mock Roads-266-2-2-8.7z». Удалите его из загрузок, чтобы скачать заново.";

#[test]
fn nxm_download_writes_mo2_meta() {
    let s = server(MockConfig::default());
    let data = add_file(&s, 1000, "Mock Roads-266-2-2-8.7z", "", 300_000);
    let dir = scratch("meta");
    let downloads = dir.join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let (m, rec) = manager(&s, &dir.join("nexus"));
    let job = nxm_enqueue(&m, 1000, &downloads).unwrap();
    assert_eq!(job.state, DownloadState::Queued);
    let done = wait_for(&m, &job.id, "done", |j| j.state == DownloadState::Done);
    assert!(m.wait_idle(Duration::from_secs(5)));
    assert_eq!(done.file_name, "Mock Roads-266-2-2-8.7z");
    let target = downloads.join("Mock Roads-266-2-2-8.7z");
    assert_eq!(done.path.as_deref(), Some(target.to_str().unwrap()));
    assert_eq!(std::fs::read(&target).unwrap(), data);
    assert!(!partial_of(&target).exists());
    assert_eq!((done.done_bytes, done.size_bytes), (300_000, Some(300_000)));
    assert_eq!(done.mod_name.as_deref(), Some("Mock & Roads"));
    assert_eq!(done.version.as_deref(), Some("2.2.8"), "file without a version: the mod version");
    // The .meta reads back the way the installer reads it.
    let meta = doryx_install::archive::DownloadMeta::read_for(&target).expect(".meta written");
    assert_eq!(meta.game_name.as_deref(), Some("SkyrimSE"));
    assert_eq!((meta.mod_id, meta.file_id), (Some(266), Some(1000)));
    assert_eq!(meta.name.as_deref(), Some("Main file 1000"));
    assert_eq!(meta.mod_name.as_deref(), Some("Mock & Roads"));
    assert_eq!(meta.version.as_deref(), Some("2.2.8"));
    assert_eq!(meta.newest_version.as_deref(), Some("2.2.8"));
    assert_eq!((meta.category, meta.file_category), (Some(51), Some(1)));
    assert_eq!(meta.repository.as_deref(), Some("Nexus"));
    assert_eq!(meta.author.as_deref(), Some("Mock Author"));
    assert!(!meta.installed && !meta.removed);
    let raw = std::fs::read_to_string(crate::meta::meta_path(&target)).unwrap();
    assert!(raw.contains("\r\nurl=\"http://127.0.0.1:"), "{raw}");
    // Events: queued → downloading → done, downloads folder changed once.
    let events = rec.events.lock().unwrap().clone();
    let states: Vec<DownloadState> = events.iter().filter_map(|e| e.first().map(|j| j.state)).collect();
    assert_eq!(states.first(), Some(&DownloadState::Queued));
    assert!(states.contains(&DownloadState::Downloading));
    assert_eq!(states.last(), Some(&DownloadState::Done));
    assert_eq!(rec.changed.load(Ordering::SeqCst), 1);
    // The job list holds no nxm key, no API key and no download URL.
    let saved = std::fs::read_to_string(dir.join("nexus").join(JOBS_FILE)).unwrap();
    for secret in ["mock-nxm-key", KEY, "signed-cdn-token", "/cdn/", "9999999999"] {
        assert!(!saved.contains(secret), "{secret} leaked into downloads.json");
    }
    // The API key never went to the download server.
    assert!(s.requests().iter().filter(|r| r.path.starts_with("/cdn/")).all(|r| !r.had_api_key));
    // Remove: the file stays unless asked.
    m.remove(&job.id, false).unwrap();
    assert!(target.exists());
    assert!(m.list().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tiny_file_listed_as_zero_bytes_downloads_and_is_not_damaged() {
    // Nexus lists some tiny files (mod 2482, a 547-byte archive) as `size_in_bytes: 0`.
    let s = server(MockConfig { zero_sizes: vec![1001], ..MockConfig::default() });
    let data = add_file(&s, 1001, "Tiny Patch-266-1-0.7z", "1.0", 547);
    let dir = scratch("zero-size");
    let downloads = dir.join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let (m, _rec) = manager(&s, &dir.join("nexus"));
    let job = enqueue(&m, &s, 1001, &downloads);
    let done = wait_for(&m, &job.id, "done or failed", |j| {
        matches!(j.state, DownloadState::Done | DownloadState::Failed)
    });
    assert_eq!(done.state, DownloadState::Done, "error: {:?}", done.error);
    assert_eq!((done.done_bytes, done.size_bytes), (547, Some(547)));
    let target = downloads.join("Tiny Patch-266-1-0.7z");
    assert_eq!(std::fs::read(&target).unwrap(), data);
    assert!(m.wait_idle(Duration::from_secs(5)));
}

#[test]
fn a_file_already_in_the_downloads_folder_is_refused_not_copied() {
    let s = server(MockConfig::default());
    s.set(|c| c.premium = true);
    let data = add_file(&s, 1000, "Mock Roads-266-2-2-8.7z", "2.2.8", 100_000);
    let dir = scratch("dupes");
    let downloads = dir.join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let (m, _) = manager(&s, &dir.join("nexus"));
    let cdn = |s: &MockServer| s.requests().iter().filter(|r| r.path.starts_with("/cdn/")).count();

    // 1. The same NAME is in the folder (an archive without .meta, e.g. from the browser): the
    //    job is resolved, then refused with the Russian text; nothing is downloaded, no `1_`.
    std::fs::write(downloads.join("Mock Roads-266-2-2-8.7z"), b"older archive").unwrap();
    let job = nxm_enqueue(&m, 1000, &downloads).unwrap();
    let failed = wait_for(&m, &job.id, "refused", |j| j.state == DownloadState::Failed);
    assert_eq!(failed.error.as_deref(), Some(ALREADY));
    assert!(m.wait_idle(Duration::from_secs(5)));
    assert_eq!(cdn(&s), 0, "nothing was downloaded");
    assert_eq!(std::fs::read(downloads.join("Mock Roads-266-2-2-8.7z")).unwrap(), b"older archive");
    assert!(!downloads.join("1_Mock Roads-266-2-2-8.7z").exists());
    // «Повторить» while the archive is still there: refused again, no `1_` either.
    m.retry(&job.id).unwrap();
    let failed = wait_for(&m, &job.id, "refused again", |j| j.state == DownloadState::Failed);
    assert_eq!(failed.error.as_deref(), Some(ALREADY));
    assert_eq!(cdn(&s), 0);
    // The user deletes the old archive: «Повторить» downloads it now.
    std::fs::remove_file(downloads.join("Mock Roads-266-2-2-8.7z")).unwrap();
    m.retry(&job.id).unwrap();
    let done = wait_for(&m, &job.id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(done.file_name, "Mock Roads-266-2-2-8.7z");
    assert_eq!(std::fs::read(downloads.join("Mock Roads-266-2-2-8.7z")).unwrap(), data);

    // 2. The same FILE (mod + file id by its .meta) again, by nxm link and by a Premium direct
    //    download: refused at once, no job, no request to Nexus.
    let asked = s.requests().len();
    let jobs = m.list().len();
    assert_eq!(nxm_enqueue(&m, 1000, &downloads).unwrap_err().to_string(), ALREADY);
    let premium = m.enqueue(Enqueue {
        source: JobSource::Premium,
        mod_id: 266,
        file_id: 1000,
        nxm: None,
        dir: downloads.clone(),
    });
    assert_eq!(premium.unwrap_err(), NexusError::AlreadyDownloaded("Mock Roads-266-2-2-8.7z".into()));
    assert_eq!((s.requests().len(), m.list().len()), (asked, jobs));
    // Renamed by the user together with its .meta: still found by the ids.
    std::fs::rename(downloads.join("Mock Roads-266-2-2-8.7z"), downloads.join("Roads.7z")).unwrap();
    std::fs::rename(
        crate::meta::meta_path(&downloads.join("Mock Roads-266-2-2-8.7z")),
        crate::meta::meta_path(&downloads.join("Roads.7z")),
    )
    .unwrap();
    assert_eq!(
        nxm_enqueue(&m, 1000, &downloads).unwrap_err(),
        NexusError::AlreadyDownloaded("Roads.7z".into())
    );
    // An MO2 download of the file (its .meta, any archive name) counts the same way.
    std::fs::remove_file(downloads.join("Roads.7z")).unwrap();
    std::fs::remove_file(crate::meta::meta_path(&downloads.join("Roads.7z"))).unwrap();
    std::fs::write(downloads.join("From MO2.7z"), b"mo2").unwrap();
    std::fs::write(
        downloads.join("From MO2.7z.meta"),
        "[General]\r\ngameName=SkyrimSE\r\nmodID=266\r\nfileID=1000\r\ninstalled=true\r\n",
    )
    .unwrap();
    assert_eq!(
        nxm_enqueue(&m, 1000, &downloads).unwrap_err(),
        NexusError::AlreadyDownloaded("From MO2.7z".into())
    );
    // Gone from the folder: a new download is allowed again.
    std::fs::remove_file(downloads.join("From MO2.7z")).unwrap();
    let again = nxm_enqueue(&m, 1000, &downloads).unwrap();
    assert_ne!(again.id, job.id);
    let again = wait_for(&m, &again.id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(again.file_name, "Mock Roads-266-2-2-8.7z");
    assert!(std::fs::read_dir(&downloads).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("1_")));

    // 3. A job of the file that is still queued or downloading is reused, not refused.
    s.set(slow);
    add_file(&s, 1001, "Slow.7z", "1", 300_000);
    let first = nxm_enqueue(&m, 1001, &downloads).unwrap();
    wait_for(&m, &first.id, "some bytes", |j| j.done_bytes > 0);
    let second = nxm_enqueue(&m, 1001, &downloads).unwrap();
    assert_eq!(second.id, first.id);
    s.set(|c| c.cdn_delay = Duration::ZERO);
    wait_for(&m, &first.id, "done", |j| j.state == DownloadState::Done);
    assert!(m.wait_idle(Duration::from_secs(10)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[allow(clippy::permissions_set_readonly_false)]
fn a_disk_error_fails_at_once_without_trying_the_next_server() {
    let s = server(MockConfig::default());
    s.set(|c| {
        slow(c);
        c.mirrors = 3;
    });
    add_file(&s, 1100, "Disk.7z", "1", 400_000);
    let dir = scratch("disk");
    let (m, _) = manager(&s, &dir.join("nexus"));
    let job = enqueue(&m, &s, 1100, &dir);
    wait_for(&m, &job.id, "some bytes", |j| j.done_bytes >= 32 * 1024);
    m.pause(&job.id).unwrap();
    assert!(m.wait_idle(Duration::from_secs(10)));
    // The partial file becomes unwritable (as with access denied on the downloads folder).
    let partial = partial_of(&dir.join("Disk.7z"));
    let mut perm = std::fs::metadata(&partial).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&partial, perm.clone()).unwrap();
    let before = s.requests().iter().filter(|r| r.path.starts_with("/cdn/")).count();
    m.resume(&job.id).unwrap();
    let failed = wait_for(&m, &job.id, "failed", |j| j.state == DownloadState::Failed);
    let err = failed.error.unwrap();
    assert!(err.starts_with("Нет доступа к файлу загрузки «Disk.7z»"), "{err}");
    let cdn: Vec<String> = s
        .requests()
        .iter()
        .filter(|r| r.path.starts_with("/cdn/"))
        .map(|r| r.query.clone())
        .collect();
    assert_eq!(cdn.len() - before, 1, "only the first server was asked: {cdn:?}");
    assert!(cdn.last().unwrap().ends_with("mirror=0"), "{cdn:?}");
    // An HTTP failure does go on to the next server: the first two answer 503.
    perm.set_readonly(false);
    std::fs::set_permissions(&partial, perm).unwrap();
    s.set(|c| {
        c.cdn_delay = Duration::ZERO;
        c.failing_mirrors = 2;
    });
    m.retry(&job.id).unwrap();
    let done = wait_for(&m, &job.id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(done.done_bytes, 400_000);
    let tried: Vec<String> = s
        .requests()
        .iter()
        .filter(|r| r.path.starts_with("/cdn/"))
        .skip(before + 1)
        .map(|r| r.query.rsplit('&').next().unwrap_or_default().to_string())
        .collect();
    assert_eq!(tried, ["mirror=0", "mirror=1", "mirror=2"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_429_on_resolve_names_the_wait_in_the_job() {
    let s = server(MockConfig::default());
    add_file(&s, 1200, "Limited.7z", "1", 1000);
    s.set(|c| {
        c.rate_limited = true;
        c.retry_after = Some(600);
    });
    let dir = scratch("job429");
    let (m, _) = manager(&s, &dir.join("nexus"));
    let job = enqueue(&m, &s, 1200, &dir);
    let failed = wait_for(&m, &job.id, "failed", |j| j.state == DownloadState::Failed);
    let err = failed.error.unwrap();
    assert!(err.starts_with("Превышен лимит запросов к Nexus Mods (429)."), "{err}");
    assert!(err.ends_with("Попробуйте снова через 10 мин."), "{err}");
    assert_eq!(s.count("/files/1200.json"), 1, "asked once, no retry loop");
    let _ = std::fs::remove_dir_all(&dir);
}

fn slow(cfg: &mut MockConfig) {
    cfg.cdn_chunk = 8 * 1024;
    cfg.cdn_delay = Duration::from_millis(15);
}

#[test]
fn pause_and_resume_continue_with_a_range_request() {
    let s = server(MockConfig::default());
    s.set(slow);
    let data = add_file(&s, 2000, "Pause Me.zip", "1.0", 400_000);
    let dir = scratch("pause");
    let (m, rec) = manager(&s, &dir.join("nexus"));
    let job = enqueue(&m, &s, 2000, &dir);
    wait_for(&m, &job.id, "some bytes", |j| j.done_bytes >= 64 * 1024);
    m.pause(&job.id).unwrap();
    assert!(m.wait_idle(Duration::from_secs(10)));
    let paused = m.get(&job.id).unwrap();
    assert_eq!(paused.state, DownloadState::Paused);
    assert!(paused.resumable);
    let partial = partial_of(&dir.join("Pause Me.zip"));
    let have = std::fs::metadata(&partial).unwrap().len();
    assert!(have > 0 && have < 400_000, "{have}");
    assert_eq!(paused.done_bytes, have);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(std::fs::metadata(&partial).unwrap().len(), have, "nothing is written while paused");
    s.set(|c| c.cdn_delay = Duration::ZERO);
    m.resume(&job.id).unwrap();
    let done = wait_for(&m, &job.id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(std::fs::read(dir.join("Pause Me.zip")).unwrap(), data);
    assert_eq!(done.done_bytes, 400_000);
    let ranges: Vec<String> = s.requests().iter().filter_map(|r| r.range.clone()).collect();
    assert_eq!(ranges, [format!("bytes={have}-")], "resume asked only for the rest");
    // Progress events are throttled (~4/s), state changes always go out.
    let n = rec.events.lock().unwrap().len();
    assert!(n < 40, "{n} events");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cdn_path_with_spaces_and_cyrillic_downloads_and_resumes() {
    // Nexus gives older files with the archive name as it is in the CDN path (the real
    // USSEP 4.3.8a link had spaces): every server, the resume and the retry must work.
    let s = server(MockConfig::default());
    s.set(|c| {
        slow(c);
        c.raw_cdn_names = true;
        c.mirrors = 2;
        c.failing_mirrors = 1;
    });
    let name = "Unofficial Skyrim Патч+HD (RU)-266-4-3-8a-1774132896.7z";
    let data = add_file(&s, 8000, name, "4.3.8a", 400_000);
    let dir = scratch("spaces");
    let (m, _) = manager(&s, &dir.join("nexus"));
    let job = enqueue(&m, &s, 8000, &dir);
    wait_for(&m, &job.id, "some bytes", |j| j.done_bytes >= 64 * 1024);
    m.pause(&job.id).unwrap();
    assert!(m.wait_idle(Duration::from_secs(10)));
    let have = m.get(&job.id).unwrap().done_bytes;
    assert!(have > 0 && have < 400_000, "{have}");
    s.set(|c| c.cdn_delay = Duration::ZERO);
    m.resume(&job.id).unwrap();
    let done = wait_for(&m, &job.id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(done.error, None);
    assert_eq!(done.file_name, name);
    assert_eq!(std::fs::read(dir.join(name)).unwrap(), data);
    // What reached the download server: the name percent-encoded once (UTF-8 bytes, `%20`),
    // `+` and the signed query as Nexus gave them; the second server after the first one's
    // 503, a Range request for the rest after the pause.
    let encoded = "/cdn/266/8000/Unofficial%20Skyrim%20%D0%9F%D0%B0%D1%82%D1%87+HD%20(RU)-266-4-3-8a-1774132896.7z";
    let cdn: Vec<_> = s.requests().into_iter().filter(|r| r.path.starts_with("/cdn/")).collect();
    assert!(cdn.iter().all(|r| r.path == encoded), "{cdn:?}");
    assert!(
        cdn.iter().all(|r| r.query.starts_with("token=signed-cdn-token&expires=9999999999&mirror=")),
        "{cdn:?}"
    );
    let statuses: Vec<(u16, Option<String>)> = cdn.iter().map(|r| (r.status, r.range.clone())).collect();
    assert_eq!(
        statuses,
        [
            (503, None),
            (200, None),
            (503, Some(format!("bytes={have}-"))),
            (206, Some(format!("bytes={have}-")))
        ]
    );
    // The .meta keeps the URLs as Nexus gave them (as MO2 does).
    let meta = std::fs::read_to_string(crate::meta::meta_path(&dir.join(name))).unwrap();
    assert!(meta.contains("/cdn/266/8000/Unofficial Skyrim Патч+HD (RU)-266"), "{meta}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancel_deletes_the_partial_file_and_retry_starts_again() {
    let s = server(MockConfig::default());
    s.set(slow);
    let data = add_file(&s, 3000, "Cancel Me.7z", "3", 300_000);
    let dir = scratch("cancel");
    let (m, _) = manager(&s, &dir.join("nexus"));
    let job = enqueue(&m, &s, 3000, &dir);
    wait_for(&m, &job.id, "some bytes", |j| j.done_bytes > 0);
    m.cancel(&job.id).unwrap();
    assert!(m.wait_idle(Duration::from_secs(10)));
    let c = m.get(&job.id).unwrap();
    assert_eq!((c.state, c.done_bytes), (DownloadState::Canceled, 0));
    assert!(!partial_of(&dir.join("Cancel Me.7z")).exists());
    assert!(!dir.join("Cancel Me.7z").exists());
    assert!(m.cancel(&job.id).is_ok(), "cancel twice is fine");
    assert!(m.pause(&job.id).is_err());
    s.set(|c| c.cdn_delay = Duration::ZERO);
    m.retry(&job.id).unwrap();
    wait_for(&m, &job.id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(std::fs::read(dir.join("Cancel Me.7z")).unwrap(), data);
    assert!(m.cancel(&job.id).is_err(), "a finished download cannot be canceled");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refused_download_link_is_asked_again_once() {
    let s = server(MockConfig::default());
    let data = add_file(&s, 4000, "Refused.7z", "1", 50_000);
    s.set(|c| c.refuse_cdn = 1);
    let dir = scratch("refused");
    let (m, _) = manager(&s, &dir.join("nexus"));
    let job = enqueue(&m, &s, 4000, &dir);
    wait_for(&m, &job.id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(std::fs::read(dir.join("Refused.7z")).unwrap(), data);
    assert_eq!(s.count("/download_link.json"), 2);
    // Refused twice: a clear error, not an endless loop (the finished archive is deleted
    // first, a file already in the folder is not downloaded again).
    m.remove(&job.id, true).unwrap();
    s.set(|c| c.refuse_cdn = 5);
    let again = enqueue(&m, &s, 4000, &dir);
    let failed = wait_for(&m, &again.id, "failed", |j| j.state == DownloadState::Failed);
    assert!(failed.error.unwrap().contains("код 403"));
    assert_eq!(s.count("/download_link.json"), 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn jobs_survive_a_restart_without_secrets_and_a_new_link_revives_them() {
    let s = server(MockConfig::default());
    s.set(slow);
    let data = add_file(&s, 5000, "Restart.7z", "5", 300_000);
    let dir = scratch("restart");
    let id;
    let have;
    {
        let (m, _) = manager(&s, &dir.join("nexus"));
        let job = enqueue(&m, &s, 5000, &dir);
        id = job.id.clone();
        wait_for(&m, &id, "some bytes", |j| j.done_bytes >= 32 * 1024);
        m.pause(&id).unwrap();
        assert!(m.wait_idle(Duration::from_secs(10)));
        have = m.get(&id).unwrap().done_bytes;
    }
    let saved = std::fs::read_to_string(dir.join("nexus").join(JOBS_FILE)).unwrap();
    assert!(!saved.contains("mock-nxm-key") && !saved.contains("signed-cdn-token"));
    s.set(|c| c.cdn_delay = Duration::ZERO);
    let (m, _) = manager(&s, &dir.join("nexus"));
    let j = m.get(&id).expect("job reloaded");
    assert_eq!((j.state, j.done_bytes), (DownloadState::Paused, have));
    // A free account cannot continue without the nxm key: the link has to be clicked again.
    m.resume(&id).unwrap();
    let failed = wait_for(&m, &id, "failed", |j| j.state == DownloadState::Failed);
    assert_eq!(failed.error.as_deref(), Some(crate::error::LINK_EXPIRED));
    // The error itself is kept beside its text while the job stays failed.
    assert_eq!(m.error_kind(&id), Some(NexusError::LinkExpired));
    // The new link re-attaches to the same job and continues the partial file.
    let revived = enqueue(&m, &s, 5000, &dir);
    assert_eq!(revived.id, id);
    wait_for(&m, &id, "done", |j| j.state == DownloadState::Done);
    assert_eq!(std::fs::read(dir.join("Restart.7z")).unwrap(), data);
    assert_eq!(m.error_kind(&id), None);
    assert!(s.requests().iter().any(|r| r.range.as_deref() == Some(&format!("bytes={have}-"))));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn at_most_two_transfers_run_at_once() {
    let s = server(MockConfig::default());
    s.set(|c| {
        c.cdn_chunk = 16 * 1024;
        c.cdn_delay = Duration::from_millis(20);
    });
    for (i, name) in [(6001, "a.7z"), (6002, "b.7z"), (6003, "c.7z")] {
        add_file(&s, i, name, "1", 120_000);
    }
    let dir = scratch("parallel");
    let (m, _) = manager(&s, &dir.join("nexus"));
    let ids: Vec<String> = [6001, 6002, 6003].iter().map(|&f| enqueue(&m, &s, f, &dir).id).collect();
    let start = Instant::now();
    let mut max_running = 0;
    while !ids.iter().all(|id| m.get(id).unwrap().state == DownloadState::Done) {
        let running = m.list().iter().filter(|j| j.state == DownloadState::Downloading).count();
        max_running = max_running.max(running);
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(max_running, 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn premium_resolve_and_update_check_through_the_client() {
    let s = server(MockConfig {
        premium: true,
        ..MockConfig::default()
    });
    add_file(&s, 7000, "Premium.7z", "2.2.8", 10);
    let c = client(&s, KEY);
    let r = c
        .resolve(&ResolveRequest {
            mod_id: 266,
            file_id: 7000,
            nxm: None,
        })
        .unwrap();
    assert_eq!((r.meta.category_id, r.meta.file_category), (51, 1));
    assert_eq!(r.urls.len(), 1);
    // Updates: the feed names mod 266, the installed version is older.
    s.set(|c| c.updated = vec![(266, crate::now_secs() - 60)]);
    let dir = scratch("updates");
    let mods = vec![
        InstalledMod {
            folder: "Mock Roads".into(),
            mod_id: 266,
            version: Some("2.2.6".into()),
            ..Default::default()
        },
        InstalledMod {
            folder: "Gone".into(),
            mod_id: 9,
            version: Some("1".into()),
            ..Default::default()
        },
    ];
    let rep = check(c.as_ref(), &dir.join("cache.json"), &mods, crate::now_secs(), Budget::default()).unwrap();
    assert_eq!((rep.total, rep.known, rep.looked_up, rep.pending), (2, 2, 2, 0));
    assert_eq!(rep.updates.len(), 1);
    assert_eq!(rep.updates[0].latest.as_deref(), Some("2.2.8"));
    // Cached: the next check asks Nexus nothing.
    let before = s.requests().len();
    let rep2 = check(c.as_ref(), &dir.join("cache.json"), &mods, crate::now_secs(), Budget::default()).unwrap();
    assert_eq!(rep2.updates, rep.updates);
    assert_eq!(s.requests().len(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_update_check_goes_past_a_mod_nexus_refuses() {
    let s = server(MockConfig::default());
    for (id, name) in [(301, "Hidden"), (302, "Second"), (303, "Third")] {
        s.add_mod(MockMod {
            mod_id: id,
            name: name.into(),
            version: "2.0".into(),
            category_id: 1,
            author: "A".into(),
            summary: String::new(),
        });
    }
    // The FIRST mod of the order answers 403 (hidden by its author).
    s.set(|c| c.forbidden_mods = vec![301]);
    let c = client(&s, KEY);
    let dir = scratch("updates403");
    let mods: Vec<InstalledMod> = [301, 302, 303]
        .iter()
        .map(|&id| InstalledMod {
            folder: format!("Mod {id}"),
            mod_id: id,
            version: Some("1.0".into()),
            ..Default::default()
        })
        .collect();
    let cache = dir.join("cache.json");
    let rep = check(c.as_ref(), &cache, &mods, crate::now_secs(), Budget::default()).unwrap();
    assert_eq!((rep.total, rep.known, rep.pending, rep.skipped), (3, 2, 1, 1));
    assert_eq!(rep.updates.iter().map(|u| u.mod_id).collect::<Vec<_>>(), [302, 303]);
    assert_eq!(rep.stopped, None);
    // The next check asks Nexus nothing (the refused mod waits a day).
    let before = s.requests().len();
    let rep2 = check(c.as_ref(), &cache, &mods, crate::now_secs(), Budget::default()).unwrap();
    assert_eq!((rep2.known, rep2.skipped, rep2.looked_up), (2, 1, 0));
    assert_eq!(s.requests().len(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// MO2 parity part 3: endorse / abstain, track / untrack and the account's lists against the
/// mock, the requests as MO2 sends them (method, path with `.json`, JSON body), Nexus's refusals
/// of one mod in Russian, the key and the limit.
#[test]
fn endorsements_and_tracking_as_mo2_sends_them() {
    use crate::error::MarkRefusal;
    let s = server(MockConfig::default());
    let c = client(&s, KEY);
    let sse = "skyrimspecialedition";
    assert_eq!(c.endorse(sse, 266, "2.2.8", true).unwrap(), "Endorsed");
    assert_eq!(s.endorsement(sse, 266).as_deref(), Some("Endorsed"));
    let r = s.requests().into_iter().last().unwrap();
    assert_eq!((r.method.as_str(), r.path.as_str(), r.query.as_str(), r.had_api_key), ("POST", "/v1/games/skyrimspecialedition/mods/266/endorse.json", "", true));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&r.body).unwrap(), serde_json::json!({"Version": "2.2.8"}));
    assert_eq!(c.endorse(sse, 266, "2.2.8", false).unwrap(), "Abstained");
    assert_eq!(s.requests().last().unwrap().path, "/v1/games/skyrimspecialedition/mods/266/abstain.json");
    // Another game's domain goes into the path as it is.
    assert_eq!(c.endorse("fallout4", 266, "1.0", true).unwrap(), "Endorsed");
    assert_eq!(s.endorsement("fallout4", 266).as_deref(), Some("Endorsed"));
    assert!(c.endorse("../users", 266, "1.0", true).is_err());

    // Tracking: POST / DELETE with the domain in the query and the id in the body.
    assert!(c.set_tracked(sse, 266, true).unwrap());
    let r = s.requests().into_iter().last().unwrap();
    assert_eq!((r.method.as_str(), r.path.as_str(), r.query.as_str(), r.status), ("POST", "/v1/user/tracked_mods.json", "domain_name=skyrimspecialedition", 201));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&r.body).unwrap(), serde_json::json!({"mod_id": 266}));
    assert!(c.set_tracked(sse, 266, true).unwrap(), "already tracked");
    assert!(s.is_tracked(sse, 266));
    assert!(!c.set_tracked(sse, 266, false).unwrap());
    let r = s.requests().into_iter().last().unwrap();
    assert_eq!((r.method.as_str(), r.status), ("DELETE", 200));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&r.body).unwrap(), serde_json::json!({"mod_id": 266}));
    // Untracking a mod that is not tracked: Nexus says so, not an error.
    assert!(!c.set_tracked(sse, 266, false).unwrap());
    assert_eq!(s.requests().last().unwrap().status, 404);
    assert!(!s.is_tracked(sse, 266));

    // The lists.
    s.set_tracked(sse, 30379, true);
    s.set_endorsement(sse, 1000, Some("Undecided"));
    let mut e = c.endorsements().unwrap();
    e.sort_by(|a, b| (a.domain.as_str(), a.mod_id).cmp(&(b.domain.as_str(), b.mod_id)));
    let e: Vec<(String, i64, String)> = e.into_iter().map(|x| (x.domain, x.mod_id, x.status)).collect();
    assert_eq!(
        e,
        [
            ("fallout4".into(), 266, "Endorsed".into()),
            (sse.into(), 266, "Abstained".into()),
            (sse.into(), 1000, "Undecided".into()),
        ]
    );
    let t = c.tracked_mods().unwrap();
    assert_eq!(t, [crate::marks::TrackedMod { domain: sse.into(), mod_id: 30379 }]);
    assert_eq!(s.requests().iter().filter(|r| r.path == "/v1/user/endorsements.json" && r.method == "GET").count(), 1);

    // Nexus's refusals of one mod.
    for (code, refusal) in [
        ("NOT_DOWNLOADED_MOD", MarkRefusal::NotDownloaded),
        ("TOO_SOON_AFTER_DOWNLOAD", MarkRefusal::TooSoon),
        ("IS_OWN_MOD", MarkRefusal::OwnMod),
    ] {
        s.set(|cfg| {
            cfg.mark_refusals.insert(500, code.into());
        });
        let err = c.endorse(sse, 500, "1.0", true).unwrap_err();
        assert_eq!(err, NexusError::MarkRefused(refusal));
    }
    assert_eq!(
        c.endorse(sse, 500, "1.0", true).unwrap_err().to_string(),
        "Nexus: свой мод одобрить нельзя"
    );
    assert_eq!(c.endorse(sse, 501, "", true).unwrap_err(), NexusError::MarkRefused(MarkRefusal::NoVersion));
    // A 500 of one mod, the key, the limit (the client then pauses: nothing leaves).
    s.set(|cfg| {
        cfg.mark_status.insert(502, 503);
    });
    assert_eq!(c.set_tracked(sse, 502, true).unwrap_err(), NexusError::Server(503));
    assert_eq!(client(&s, "wrong-key-0002").endorse(sse, 266, "1", true).unwrap_err(), NexusError::InvalidKey);
    s.set(|cfg| {
        cfg.mark_status.insert(503, 401);
        cfg.mark_status.insert(504, 429);
        cfg.retry_after = Some(120);
    });
    assert_eq!(c.set_tracked(sse, 503, false).unwrap_err(), NexusError::InvalidKey);
    assert_eq!(c.endorse(sse, 504, "1", true).unwrap_err(), NexusError::RateLimited(Some(120)));
    let before = s.requests().len();
    assert!(matches!(c.tracked_mods().unwrap_err(), NexusError::RateLimited(Some(_))));
    assert_eq!(s.requests().len(), before, "paused after the 429");
}
