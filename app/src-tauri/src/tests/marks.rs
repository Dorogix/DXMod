//! MO2 parity part 3, stage 1: Nexus marks (`setNexusMark`, `syncNexusMarks`) against the loopback
//! Nexus look-alike (`doryx_nexus::mock`) — the key goes to a TEST credential target (removed
//! afterwards), never the real one — and the colour of a mod (`setModColor`). Every action, rows of
//! one Nexus mod sharing one request, game domains, Nexus's refusals in Russian, the key and the
//! limit stopping the rest, «не буду одобрять» without a key, the sync rules, `meta.ini` changed in
//! its key only (byte for byte: CRLF with a BOM, LF, Cyrillic), the refusals, no «Машина времени»
//! event and nothing «вне DXMod» later.

use std::sync::atomic::{AtomicU32, Ordering};

use doryx_nexus::credentials;
use doryx_nexus::mock::{MockConfig, MockServer};

use super::*;
use crate::api::{EndorseState, ModRow, NexusMarkAction as A, TimelineQuery};
use crate::listedit::marks::BUSY;
use crate::uninstall::GONE;

const KEY: &str = "mock-api-key-0001";
const SSE: &str = "skyrimspecialedition";

/// A per-test credential target; deleted on drop (asserted gone).
struct TestTarget(String);

impl TestTarget {
    fn new(tag: &str) -> TestTarget {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = format!(
            "{}-apptest-marks-{tag}-{}-{}",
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
        if !std::thread::panicking() {
            assert!(credentials::load(&self.0).unwrap().is_none());
        }
    }
}

/// Base Mod's `meta.ini` as MO2 writes it: a BOM, CRLF, a quoted Cyrillic note, a key DXMod does
/// not know, the `[installedFiles]` array after `[General]`.
const BASE_META: &str = "\u{feff}[General]\r\ngameName=SkyrimSE\r\nmodid=266\r\nversion=1.1\r\n\
     comments=\"Не обновлять, «патч»\"\r\nzzUnknown=@Variant(\\0\\0\\0\\x7f)\r\n\r\n\
     [installedFiles]\r\n1\\modid=266\r\n1\\fileid=1000\r\nsize=1\r\n";
/// Patch Mod: the same Nexus mod (empty `gameName` = Skyrim SE), LF line ends, MO2's colour with
/// alpha 200, a Cyrillic note.
const PATCH_META: &str = "[General]\ngameName=\nmodid=266\nversion=1.0.2\n\
     color=@Variant(\\0\\0\\0\\x43\\x1\\xc8\\xc8\\xe9\\xe9\\x83\\x83\\x5\\x5\\0\\0)\nnotes=Заметка\n";
/// Off Mod: mod 266 of another game.
const OFF_META: &str = "[General]\r\ngameName=Fallout4\r\nmodid=266\r\nversion=3.0\r\n";
/// Broken Mod: a local «не буду» and tracked.
const BROKEN_META: &str = "[General]\r\ngameName=skyrimse\r\nmodid=500\r\nversion=0.5\r\nendorsed=3\r\ntracked=1\r\n";

/// The fake build with Nexus pages: Base Mod and Patch Mod = Skyrim SE 266, Off Mod = Fallout 4
/// 266, Broken Mod = 500, SKSE64 = 30379, Tools Mod without `meta.ini`, a copy «Base Mod_backup1»
/// of Base Mod and a DLC row (Dawnguard.esm in Data).
fn build(name: &str) -> Fake {
    let f = fake_instance(name);
    let m = &f.mods;
    write(&m.join(r"Base Mod\meta.ini"), BASE_META);
    write(&m.join(r"Patch Mod\meta.ini"), PATCH_META);
    write(&m.join(r"Off Mod\meta.ini"), OFF_META);
    write(&m.join(r"Broken Mod\meta.ini"), BROKEN_META);
    write(&m.join(r"Base Mod_backup1\meta.ini"), BASE_META);
    write(&m.join(r"Base Mod_backup1\BaseMod.esm"), tes4(true, false, &["Skyrim.esm"]));
    write(&f.data.join("Dawnguard.esm"), tes4(true, false, &["Skyrim.esm"]));
    f
}

fn keyed(f: &Fake, server: &MockServer, tag: &str) -> (Arc<Core>, TestTarget) {
    let target = TestTarget::new(tag);
    let (core, _log) = open(f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    core.set_nexus_api_key(KEY).unwrap();
    (core, target)
}

fn row(core: &Core, name: &str) -> ModRow {
    core.list_mods().unwrap().into_iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name}"))
}

fn meta(f: &Fake, name: &str) -> Vec<u8> {
    fs::read(f.mods.join(name).join("meta.ini")).unwrap()
}

/// Requests to `path` (without the query).
fn sent(server: &MockServer, path: &str) -> Vec<doryx_nexus::mock::RequestLog> {
    server.requests().into_iter().filter(|r| r.path == path).collect()
}

fn events(core: &Core) -> usize {
    core.list_timeline(&TimelineQuery { limit: 1000, before: None }).unwrap().len()
}

#[test]
fn every_action_on_the_mock_and_meta_ini_byte_for_byte() {
    let f = build("marks-actions");
    let server = MockServer::start(MockConfig::default());
    let (core, _target) = keyed(&f, &server, "actions");
    let before_events = events(&core);
    let (base, patch, off, sep, tools) = (
        id_of(&core, "Base Mod"),
        id_of(&core, "Patch Mod"),
        id_of(&core, "Off Mod"),
        id_of(&core, "Gameplay_separator"),
        id_of(&core, "Tools Mod"),
    );
    let (copy, dlc) = (id_of(&core, "Base Mod_backup1"), id_of(&core, "DLC: Dawnguard"));
    // Unknown before any sync; MO2's 3 and 1 read back.
    let r = row(&core, "Base Mod");
    assert_eq!((r.endorsed, r.tracked), (None, None));
    let r = row(&core, "Broken Mod");
    assert_eq!((r.endorsed, r.tracked), (Some(EndorseState::Never), Some(true)));
    assert_eq!(row(&core, "Gameplay_separator").endorsed, None);
    let names = |ids: &[u32]| -> Vec<String> {
        let rows = core.list_mods().unwrap();
        ids.iter().map(|id| rows.iter().find(|m| m.id == *id).unwrap().display_name.clone()).collect()
    };

    // Endorse: Base and Patch are one Nexus mod (one request, the first row's version); both rows
    // follow, the copy does not; the separator, the mod without a page, the copy and the DLC row
    // are skipped by name.
    let r = core.set_nexus_mark(&[base, patch, sep, tools, copy, dlc], A::Endorse).unwrap();
    assert_eq!(r.skipped, names(&[sep, tools, copy, dlc]));
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!((r.changed, r.message.as_str()), (2, "Одобрено на Nexus: 1, пропущено: 4"));
    let posts = sent(&server, "/v1/games/skyrimspecialedition/mods/266/endorse.json");
    assert_eq!(posts.len(), 1);
    assert_eq!((posts[0].method.as_str(), posts[0].had_api_key), ("POST", true));
    assert_eq!(serde_json::from_str::<Value>(&posts[0].body).unwrap(), serde_json::json!({"Version": "1.1"}));
    assert_eq!(server.endorsement(SSE, 266).as_deref(), Some("Endorsed"));
    // Only `endorsed` is added: BOM, CRLF, the Cyrillic note, the unknown key and the array stay.
    let base_1 = BASE_META.replace("x7f)\r\n\r\n", "x7f)\r\nendorsed=1\r\n\r\n");
    assert_eq!(String::from_utf8(meta(&f, "Base Mod")).unwrap(), base_1);
    assert_eq!(String::from_utf8(meta(&f, "Patch Mod")).unwrap(), format!("{PATCH_META}endorsed=1\n"));
    assert_eq!(meta(&f, "Base Mod_backup1"), BASE_META.as_bytes(), "a copy never follows");
    assert_eq!(meta(&f, "Off Mod"), OFF_META.as_bytes(), "another game's mod 266");
    assert_eq!(row(&core, "Patch Mod").endorsed, Some(EndorseState::Yes));

    // Abstain: Nexus says «Abstained» = MO2's 3, in place.
    let r = core.set_nexus_mark(&[patch], A::Unendorse).unwrap();
    assert_eq!((r.changed, r.message.as_str()), (2, "Одобрение убрано: 1"));
    assert_eq!(sent(&server, "/v1/games/skyrimspecialedition/mods/266/abstain.json").len(), 1);
    assert_eq!(String::from_utf8(meta(&f, "Base Mod")).unwrap(), base_1.replace("endorsed=1", "endorsed=3"));
    assert_eq!(row(&core, "Base Mod").endorsed, Some(EndorseState::Never));

    // «Не буду одобрять»: local, no request; another game's domain for the requests.
    let n = server.requests().len();
    let r = core.set_nexus_mark(&[off], A::Never).unwrap();
    assert_eq!((r.changed, r.message.as_str()), (1, "Отмечено «не буду одобрять»: 1"));
    assert_eq!(server.requests().len(), n);
    assert_eq!(String::from_utf8(meta(&f, "Off Mod")).unwrap(), format!("{OFF_META}endorsed=3\r\n"));
    core.set_nexus_mark(&[off], A::Endorse).unwrap();
    assert_eq!(sent(&server, "/v1/games/fallout4/mods/266/endorse.json").len(), 1);
    assert_eq!(server.endorsement("fallout4", 266).as_deref(), Some("Endorsed"));
    assert_eq!(row(&core, "Off Mod").endorsed, Some(EndorseState::Yes));
    assert_eq!(row(&core, "Base Mod").endorsed, Some(EndorseState::Never), "Skyrim SE's 266 untouched");

    // Tracking: POST / DELETE with the domain in the query and the id in the body.
    let r = core.set_nexus_mark(&[base], A::Track).unwrap();
    assert_eq!((r.changed, r.message.as_str()), (2, "Отслеживается на Nexus: 1"));
    let t = sent(&server, "/v1/user/tracked_mods.json");
    assert_eq!((t[0].method.as_str(), t[0].query.as_str()), ("POST", "domain_name=skyrimspecialedition"));
    assert_eq!(serde_json::from_str::<Value>(&t[0].body).unwrap(), serde_json::json!({"mod_id": 266}));
    assert!(server.is_tracked(SSE, 266));
    assert_eq!(
        String::from_utf8(meta(&f, "Base Mod")).unwrap(),
        BASE_META.replace("x7f)\r\n\r\n", "x7f)\r\nendorsed=3\r\ntracked=1\r\n\r\n")
    );
    assert_eq!(String::from_utf8(meta(&f, "Patch Mod")).unwrap(), format!("{PATCH_META}endorsed=3\ntracked=1\n"));
    assert_eq!(row(&core, "Patch Mod").tracked, Some(true));
    // Already tracked: nothing is sent (as MO2's `track()`), nothing written.
    let n = server.requests().len();
    let r = core.set_nexus_mark(&[patch], A::Track).unwrap();
    assert_eq!((r.changed, r.unchanged, r.message.as_str()), (0, 1, "Отслеживается на Nexus: 0, уже так: 1"));
    assert_eq!(server.requests().len(), n);
    let r = core.set_nexus_mark(&[patch], A::Untrack).unwrap();
    assert_eq!((r.changed, r.message.as_str()), (2, "Больше не отслеживается: 1"));
    assert_eq!(sent(&server, "/v1/user/tracked_mods.json").last().unwrap().method, "DELETE");
    assert_eq!(row(&core, "Base Mod").tracked, Some(false));
    // Untracking again: not tracked, nothing sent.
    let n = server.requests().len();
    let r = core.set_nexus_mark(&[patch], A::Untrack).unwrap();
    assert!(r.failed.is_empty() && r.changed == 0 && r.unchanged == 1, "{r:?}");
    assert_eq!(server.requests().len(), n);
    assert_eq!(String::from_utf8(meta(&f, "Patch Mod")).unwrap(), format!("{PATCH_META}endorsed=3\ntracked=0\n"));

    // Unknown ids are refused before anything is sent.
    let n = server.requests().len();
    assert_eq!(core.set_nexus_mark(&[base, 99_999], A::Endorse).unwrap_err().0, GONE);
    assert_eq!(server.requests().len(), n);

    // Metadata only: no event now, nothing «вне DXMod» at the next open.
    assert_eq!(events(&core), before_events);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    let (core, _log) = open(&f);
    assert_eq!(events(&core), before_events, "nothing «вне DXMod» at the next open");
    assert_eq!(row(&core, "Base Mod").endorsed, Some(EndorseState::Never));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn refusals_of_one_mod_and_errors_that_stop_the_rest() {
    let f = build("marks-refusals");
    let m = &f.mods;
    write(&m.join(r"Broken Mod\meta.ini"), "[General]\r\nmodid=501\r\nversion=1\r\n");
    write(&m.join(r"Tools Mod\meta.ini"), "[General]\r\nmodid=502\r\nversion=1\r\n");
    write(&m.join(r"SKSE64\meta.ini"), "[General]\r\nmodid=503\r\nversion=2.2.6\r\n");
    write(&m.join(r"Patch Mod\meta.ini"), "[General]\r\nmodid=504\r\n");
    write(&m.join(r"Off Mod\meta.ini"), "[General]\r\ngameName=Skyrim Special Edition\r\nmodid=505\r\nversion=1\r\n");
    let server = MockServer::start(MockConfig::default());
    server.set(|c| {
        c.mark_refusals.insert(501, "NOT_DOWNLOADED_MOD".into());
        c.mark_refusals.insert(502, "TOO_SOON_AFTER_DOWNLOAD".into());
        c.mark_refusals.insert(503, "IS_OWN_MOD".into());
    });
    let (core, target) = keyed(&f, &server, "refusals");
    let ids: Vec<u32> = ["Broken Mod", "Tools Mod", "SKSE64", "Patch Mod", "Off Mod", "Base Mod"].iter().map(|n| id_of(&core, n)).collect();
    let before: Vec<Vec<u8>> = ["Broken Mod", "Tools Mod", "SKSE64", "Patch Mod", "Off Mod"].iter().map(|n| meta(&f, n)).collect();

    // Nexus's refusals of one mod, in Russian; the others go on.
    let r = core.set_nexus_mark(&ids, A::Endorse).unwrap();
    let reasons: Vec<(u32, &str)> = r.failed.iter().map(|x| (x.mod_id, x.reason.as_str())).collect();
    assert_eq!(
        reasons,
        [
            (ids[4], "Неизвестная игра «Skyrim Special Edition» в meta.ini (gameName) — DXMod не знает её раздел на Nexus"),
            (ids[0], "Nexus: вы ещё не скачивали этот мод с этого аккаунта"),
            (ids[1], "Nexus: одобрить можно только через 15 минут после скачивания"),
            (ids[2], "Nexus: свой мод одобрить нельзя"),
            (ids[3], "Nexus: у мода не указана версия — впишите её в «Сведения» и повторите"),
        ]
    );
    assert_eq!(r.failed[1].name, "Broken Mod");
    assert_eq!((r.changed, r.message.as_str()), (1, "Одобрено на Nexus: 1, не вышло: 5"));
    assert_eq!(row(&core, "Base Mod").endorsed, Some(EndorseState::Yes));
    let after: Vec<Vec<u8>> = ["Broken Mod", "Tools Mod", "SKSE64", "Patch Mod", "Off Mod"].iter().map(|n| meta(&f, n)).collect();
    assert_eq!(after, before, "refused mods are not written");

    // A refused key stops the rest: each mod not sent yet gets the reason; what went before is kept.
    let invalid = doryx_nexus::NexusError::InvalidKey.to_string();
    server.set(|c| {
        c.mark_status.insert(502, 401);
    });
    let n = sent(&server, "/v1/user/tracked_mods.json").len();
    let r = core.set_nexus_mark(&[ids[0], ids[1], ids[2], ids[5]], A::Track).unwrap();
    assert_eq!(sent(&server, "/v1/user/tracked_mods.json").len(), n + 2, "nothing after the 401");
    let reasons: Vec<(u32, String)> = r.failed.iter().map(|x| (x.mod_id, x.reason.clone())).collect();
    assert_eq!(
        reasons,
        [
            (ids[1], invalid.clone()),
            (ids[2], format!("Не отправлено: {invalid}")),
            (ids[5], format!("Не отправлено: {invalid}")),
        ]
    );
    assert_eq!((r.changed, row(&core, "Broken Mod").tracked), (1, Some(true)));
    assert_eq!(row(&core, "Base Mod").tracked, None);

    // The limit (429) stops the rest too, with the wait Nexus named.
    server.set(|c| {
        c.mark_status.insert(502, 429);
        c.retry_after = Some(120);
    });
    let r = core.set_nexus_mark(&[ids[1], ids[5]], A::Track).unwrap();
    let limit = "Превышен лимит запросов к Nexus Mods (429). Попробуйте снова через 2 мин.";
    assert_eq!(r.failed[0].reason, limit);
    assert_eq!(r.failed[1].reason, format!("Не отправлено: {limit}"));
    assert_eq!((r.changed, r.message.as_str()), (0, "Отслеживается на Nexus: 0, не вышло: 2"));
    // The client now pauses: nothing leaves.
    let n = server.requests().len();
    let r = core.set_nexus_mark(&[ids[5]], A::Track).unwrap();
    assert!(r.failed[0].reason.starts_with("Превышен лимит"), "{r:?}");
    assert_eq!(server.requests().len(), n);
    let e = core.sync_nexus_marks().unwrap_err();
    assert!(e.0.starts_with("Превышен лимит"), "{e}");

    // Without a key: «не буду одобрять» still works (local), the requests say what to do.
    core.forget_nexus_api_key().unwrap();
    let r = core.set_nexus_mark(&[ids[5]], A::Never).unwrap();
    assert_eq!((r.changed, row(&core, "Base Mod").endorsed), (1, Some(EndorseState::Never)));
    let no_key = doryx_nexus::NexusError::NoKey.to_string();
    assert_eq!(core.set_nexus_mark(&[ids[5]], A::Endorse).unwrap_err().0, no_key);
    // Nothing to send: no key needed.
    let r = core.set_nexus_mark(&[ids[5]], A::Unendorse).unwrap();
    assert_eq!((r.changed, r.unchanged, r.message.as_str()), (0, 1, "Одобрение убрано: 0, уже так: 1"));
    assert_eq!(core.set_nexus_mark(&[ids[5]], A::Untrack).unwrap().unchanged, 1);
    assert_eq!(core.sync_nexus_marks().unwrap_err().0, no_key);
    assert_eq!(server.requests().len(), n);
    drop(target);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn sync_follows_the_accounts_lists() {
    let f = build("marks-sync");
    let m = &f.mods;
    // Tools Mod: the same Nexus mod as Broken Mod, nothing local; Latin Mod: a meta.ini that is
    // not UTF-8 (never written).
    write(&m.join(r"Tools Mod\meta.ini"), "[General]\r\ngameName=SkyrimSE\r\nmodid=500\r\n");
    let latin = b"[General]\r\nmodid=700\r\ncomments=caf\xe9\r\n".to_vec();
    write(&m.join(r"Latin Mod\meta.ini"), &latin);
    write(&m.join(r"Latin Mod\a.txt"), "a");
    let list = fs::read_to_string(f.profile.join("modlist.txt")).unwrap();
    write(&f.profile.join("modlist.txt"), list.replace("+Tools Mod\r\n", "+Tools Mod\r\n+Latin Mod\r\n"));
    let server = MockServer::start(MockConfig::default());
    server.set_endorsement(SSE, 266, Some("Endorsed"));
    server.set_endorsement(SSE, 30379, Some("Abstained"));
    server.set_endorsement(SSE, 500, Some("Undecided"));
    server.set_endorsement("skyrim", 266, Some("Endorsed"));
    server.set_tracked(SSE, 30379, true);
    server.set_tracked("fallout4", 266, true);
    server.set_tracked(SSE, 700, true);
    let (core, _target) = keyed(&f, &server, "sync");
    let before_events = events(&core);
    // A local «не буду» on Patch Mod only (MO2 marks the selected rows, not the others of 266).
    let r = core.set_nexus_mark(&[id_of(&core, "Patch Mod")], A::Never).unwrap();
    assert_eq!((r.changed, r.message.as_str()), (1, "Отмечено «не буду одобрять»: 1"));
    assert_eq!(meta(&f, "Base Mod"), BASE_META.as_bytes());
    assert_eq!(row(&core, "Patch Mod").endorsed, Some(EndorseState::Never));
    let copy = meta(&f, "Base Mod_backup1");

    let r = core.sync_nexus_marks().unwrap();
    let marks = |name: &str| {
        let r = row(&core, name);
        (r.endorsed, r.tracked)
    };
    use EndorseState::{Never, No, Yes};
    // «Endorsed» wins over a local «не буду» (unlike MO2); «Abstained» = 3; another status keeps a
    // local 3 and is 0 otherwise; a mod not in the list keeps what it has (Off Mod: no key);
    // another game's entry is that game's; tracked 1 from the list, 0 only where it was 1.
    assert_eq!(marks("Base Mod"), (Some(Yes), None));
    assert_eq!(marks("Patch Mod"), (Some(Yes), None));
    assert_eq!(marks("SKSE64"), (Some(Never), Some(true)));
    assert_eq!(marks("Broken Mod"), (Some(Never), Some(false)));
    assert_eq!(marks("Tools Mod"), (Some(No), None));
    assert_eq!(marks("Off Mod"), (None, Some(true)));
    assert_eq!(String::from_utf8(meta(&f, "Base Mod")).unwrap(), BASE_META.replace("x7f)\r\n\r\n", "x7f)\r\nendorsed=1\r\n\r\n"));
    assert_eq!(String::from_utf8(meta(&f, "Off Mod")).unwrap(), format!("{OFF_META}tracked=1\r\n"));
    assert_eq!(marks("Gameplay_separator"), (None, None));
    assert_eq!(meta(&f, "Base Mod_backup1"), copy, "copies are not synced");
    assert_eq!(meta(&f, "Latin Mod"), latin);
    assert_eq!(r.failed.len(), 1);
    assert_eq!((r.failed[0].name.as_str(), r.failed[0].reason.as_str()), ("Latin Mod", crate::listedit::meta::NOT_UTF8));
    assert_eq!(r.changed, 6);
    assert_eq!(r.message, "Сверено с Nexus: одобрено 2, отслеживается 3; изменено отметок: 6, не записано: 1");
    assert_eq!(sent(&server, "/v1/user/endorsements.json").len(), 1);
    assert_eq!(sent(&server, "/v1/user/tracked_mods.json").len(), 1);
    // Only the two keys: SKSE64's MO2 meta.ini keeps everything else.
    let skse = String::from_utf8(meta(&f, "SKSE64")).unwrap();
    assert!(skse.starts_with("[General]\r\nmodid=30379\r\nversion=2.2.6\r\nnewestVersion=2.2.8\r\ncategory=\"24,\"\r\n"), "{skse}");
    assert!(skse.ends_with("</body></html>\"\r\nendorsed=3\r\ntracked=1\r\n"), "{skse}");
    assert!(!core.events.tasks().iter().any(|t| t.id == crate::listedit::marks::TASK_MARKS));

    // Again: nothing changes, nothing is written.
    let stamp = fs::metadata(f.mods.join(r"Base Mod\meta.ini")).unwrap().modified().unwrap();
    let r = core.sync_nexus_marks().unwrap();
    assert_eq!((r.changed, r.failed.len()), (0, 1));
    assert_eq!(fs::metadata(f.mods.join(r"Base Mod\meta.ini")).unwrap().modified().unwrap(), stamp);

    // Nexus says otherwise now: an endorsement made here and a tracking are gone there.
    server.set_endorsement(SSE, 266, None);
    server.set_tracked(SSE, 30379, false);
    let r = core.sync_nexus_marks().unwrap();
    assert_eq!(r.changed, 3);
    assert_eq!(marks("Base Mod"), (Some(No), None));
    assert_eq!(marks("Patch Mod"), (Some(No), None));
    assert_eq!(marks("SKSE64"), (Some(Never), Some(false)));
    // A refused key: an error, nothing written.
    let snapshot = tree(&f.mods);
    server.set(|c| c.api_key = "another-key".into());
    let e = core.sync_nexus_marks().unwrap_err();
    assert!(e.0.contains("(401)"), "{e}");
    assert_eq!(tree(&f.mods), snapshot);
    assert_eq!(events(&core), before_events);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn refused_while_mo2_runs_and_in_service_profiles() {
    let _g = lock(&PROCESS_TESTS);
    let f = build("marks-refused");
    let server = MockServer::start(MockConfig::default());
    let (core, _target) = keyed(&f, &server, "refused");
    let base = id_of(&core, "Base Mod");
    let snapshot = tree(&f.mods);
    let n = server.requests().len();

    // DXMod's service profiles.
    let real = core.with_session(|s| Ok(s.profile.name.clone())).unwrap();
    for name in crate::state::TEST_PROFILES {
        core.with_session_mut(|s| {
            s.profile.name = name.into();
            Ok(())
        })
        .unwrap();
        for action in [A::Endorse, A::Never, A::Track] {
            let e = core.set_nexus_mark(&[base], action).unwrap_err();
            assert!(e.0.starts_with("Открыт служебный профиль DXMod"), "{e}");
        }
        assert!(core.sync_nexus_marks().unwrap_err().0.starts_with("Открыт служебный профиль DXMod"));
        assert!(core.set_mod_color(&[base], Some("#102030")).unwrap_err().0.starts_with("Открыт служебный профиль DXMod"));
    }
    core.with_session_mut(|s| {
        s.profile.name = real;
        Ok(())
    })
    .unwrap();

    // MO2 running.
    let mo2 = f.inst.join("ModOrganizer.exe");
    fs::copy(probe_exe(), &mo2).unwrap();
    let mut child = std::process::Command::new(&mo2).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let results = [
        core.set_nexus_mark(&[base], A::Endorse).map(drop),
        core.set_nexus_mark(&[base], A::Never).map(drop),
        core.sync_nexus_marks().map(drop),
        core.set_mod_color(&[base], Some("#102030")),
    ];
    let _ = child.kill();
    let _ = child.wait();
    for r in results {
        assert!(r.unwrap_err().0.contains("Mod Organizer 2"));
    }
    assert_eq!(server.requests().len(), n, "nothing sent");
    assert_eq!(tree(&f.mods), snapshot, "nothing written");

    // One marks call at a time.
    let busy = core.nexus.marks.lock().unwrap();
    assert_eq!(core.set_nexus_mark(&[base], A::Never).unwrap_err().0, BUSY);
    assert_eq!(core.sync_nexus_marks().unwrap_err().0, BUSY);
    drop(busy);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

#[test]
fn the_colour_of_a_mod() {
    let f = build("marks-colour");
    let (core, _log) = open(&f);
    let before_events = events(&core);
    let (base, patch, sep, copy, dlc) = (
        id_of(&core, "Base Mod"),
        id_of(&core, "Patch Mod"),
        id_of(&core, "Gameplay_separator"),
        id_of(&core, "Base Mod_backup1"),
        id_of(&core, "DLC: Dawnguard"),
    );
    let copy_meta = meta(&f, "Base Mod_backup1");
    core.set_mod_color(&[base, sep, copy, dlc, base], Some("#E98305")).unwrap();
    let opaque = crate::listedit::meta::qcolor_value(0xe9, 0x83, 0x05, 255);
    assert_eq!(
        String::from_utf8(meta(&f, "Base Mod")).unwrap(),
        BASE_META.replace("x7f)\r\n\r\n", &format!("x7f)\r\ncolor={opaque}\r\n\r\n"))
    );
    assert_eq!(String::from_utf8(meta(&f, "Gameplay_separator")).unwrap(), format!("[General]\r\ncolor={opaque}\r\n"));
    assert_eq!(meta(&f, "Base Mod_backup1"), copy_meta, "copies are skipped");
    assert_eq!(row(&core, "Base Mod").color.as_deref(), Some("#e98305"));
    assert_eq!(row(&core, "Gameplay_separator").color.as_deref(), Some("#e98305"));
    // The alpha MO2 set stays (LF file).
    core.set_mod_color(&[patch], Some("#102030")).unwrap();
    let with_alpha = crate::listedit::meta::qcolor_value(0x10, 0x20, 0x30, 200);
    assert_eq!(
        String::from_utf8(meta(&f, "Patch Mod")).unwrap(),
        format!("[General]\ngameName=\nmodid=266\nversion=1.0.2\ncolor={with_alpha}\nnotes=Заметка\n")
    );
    // `null` = MO2's «Reset Color»: the key goes.
    core.set_mod_color(&[base, patch], None).unwrap();
    assert_eq!(meta(&f, "Base Mod"), BASE_META.as_bytes());
    assert!(!String::from_utf8(meta(&f, "Patch Mod")).unwrap().contains("color="));
    assert_eq!(row(&core, "Base Mod").color, None);
    // Refusals.
    assert_eq!(core.set_mod_color(&[base], Some("#e9830")).unwrap_err().0, crate::listedit::COLOR);
    assert_eq!(core.set_mod_color(&[base, 99_999], Some("#e98305")).unwrap_err().0, GONE);
    assert_eq!(meta(&f, "Base Mod"), BASE_META.as_bytes());
    // The separator's own command stays.
    core.set_separator_color(sep, None).unwrap();
    assert_eq!(row(&core, "Gameplay_separator").color, None);
    assert_eq!(events(&core), before_events);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Supervisor's finding (02.12): a request goes only where the mark changes, as MO2's
/// `ModInfoRegular::endorse()` / `track()`; rows already so are `unchanged`; «не буду» marks the
/// selected rows only; nothing to send needs no key; more than one request shows the task.
#[test]
fn only_what_changes_is_sent() {
    let f = build("marks-only-changes");
    let m = &f.mods;
    let base_on = BASE_META.replace("x7f)\r\n\r\n", "x7f)\r\nendorsed=1\r\ntracked=1\r\n\r\n");
    write(&m.join(r"Base Mod\meta.ini"), &base_on);
    let broken = "[General]\r\nmodid=500\r\nversion=0.5\r\nendorsed=0\r\n";
    write(&m.join(r"Broken Mod\meta.ini"), broken);
    let server = MockServer::start(MockConfig::default());
    let target = TestTarget::new("only");
    let (core, log) = open(&f);
    core.nexus.use_test_server(&server.api_base, &target.0);
    // No key: a request that is needed says so, and nothing is written.
    assert_eq!(
        core.set_nexus_mark(&[id_of(&core, "Broken Mod")], A::Endorse).unwrap_err().0,
        doryx_nexus::NexusError::NoKey.to_string()
    );
    assert_eq!(meta(&f, "Broken Mod"), broken.as_bytes());
    core.set_nexus_api_key(KEY).unwrap();
    let (base, patch, brk, skse) = (id_of(&core, "Base Mod"), id_of(&core, "Patch Mod"), id_of(&core, "Broken Mod"), id_of(&core, "SKSE64"));
    let abstains = || sent(&server, "/v1/games/skyrimspecialedition/mods/266/abstain.json").len()
        + sent(&server, "/v1/games/skyrimspecialedition/mods/500/abstain.json").len();

    // Unendorse an endorsed and a not endorsed mod: exactly one abstain; the second file untouched.
    let r = core.set_nexus_mark(&[base, brk], A::Unendorse).unwrap();
    assert_eq!(abstains(), 1);
    assert_eq!(sent(&server, "/v1/games/skyrimspecialedition/mods/266/abstain.json").len(), 1);
    assert_eq!((r.changed, r.unchanged, r.message.as_str()), (2, 1, "Одобрение убрано: 1, уже так: 1"));
    assert_eq!(meta(&f, "Broken Mod"), broken.as_bytes());
    assert_eq!(row(&core, "Patch Mod").endorsed, Some(EndorseState::Never), "rows of one Nexus mod follow");

    // Track a tracked and a not tracked mod: one POST, for the second.
    let base_now = meta(&f, "Base Mod");
    let tracked = || sent(&server, "/v1/user/tracked_mods.json");
    let r = core.set_nexus_mark(&[base, brk], A::Track).unwrap();
    let t = tracked();
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].method.as_str(), serde_json::from_str::<Value>(&t[0].body).unwrap()), ("POST", serde_json::json!({"mod_id": 500})));
    assert_eq!((r.changed, r.unchanged), (1, 1));
    assert_eq!(meta(&f, "Base Mod"), base_now);
    // Untrack a tracked and a never tracked mod (no key = «no», as MO2): one DELETE, SKSE64 untouched.
    let skse_meta = meta(&f, "SKSE64");
    let r = core.set_nexus_mark(&[base, skse], A::Untrack).unwrap();
    let t = tracked();
    assert_eq!((t.len(), t[1].method.as_str()), (2, "DELETE"));
    assert_eq!(serde_json::from_str::<Value>(&t[1].body).unwrap(), serde_json::json!({"mod_id": 266}));
    assert_eq!((r.changed, r.unchanged), (2, 1));
    assert_eq!(meta(&f, "SKSE64"), skse_meta);
    assert_eq!((row(&core, "Base Mod").tracked, row(&core, "Patch Mod").tracked), (Some(false), Some(false)));

    // Two requests: the task shows while they run, gone after.
    let r = core.set_nexus_mark(&[brk, skse], A::Endorse).unwrap();
    assert_eq!((r.changed, r.unchanged, r.message.as_str()), (2, 0, "Одобрено на Nexus: 2"));
    let task_seen = lock(&log).iter().any(|(n, v)| {
        n == EV_TASKS && v.as_array().is_some_and(|a| a.iter().any(|x| x["id"] == crate::listedit::marks::TASK_MARKS))
    });
    assert!(task_seen);
    assert!(!core.events.tasks().iter().any(|t| t.id == crate::listedit::marks::TASK_MARKS));
    // Both endorsed now: nothing sent, and no key needed for that.
    core.forget_nexus_api_key().unwrap();
    let n = server.requests().len();
    let r = core.set_nexus_mark(&[brk, skse], A::Endorse).unwrap();
    assert_eq!((r.changed, r.unchanged, r.message.as_str()), (0, 2, "Одобрено на Nexus: 0, уже так: 2"));
    assert_eq!(server.requests().len(), n);
    core.set_nexus_api_key(KEY).unwrap();

    // «Не буду» marks the selected row only, not the other rows of its Nexus mod (MO2).
    core.set_nexus_mark(&[base, patch], A::Endorse).unwrap();
    let base_now = meta(&f, "Base Mod");
    let r = core.set_nexus_mark(&[patch], A::Never).unwrap();
    assert_eq!((r.changed, r.unchanged), (1, 0));
    assert_eq!(meta(&f, "Base Mod"), base_now);
    assert_eq!((row(&core, "Base Mod").endorsed, row(&core, "Patch Mod").endorsed), (Some(EndorseState::Yes), Some(EndorseState::Never)));
    assert_eq!(core.set_nexus_mark(&[patch], A::Never).unwrap().unchanged, 1);
    // One of two rows of a mod needs it: one request, with that row's version; both follow.
    let r = core.set_nexus_mark(&[base, patch], A::Endorse).unwrap();
    let posts = sent(&server, "/v1/games/skyrimspecialedition/mods/266/endorse.json");
    assert_eq!(serde_json::from_str::<Value>(&posts.last().unwrap().body).unwrap(), serde_json::json!({"Version": "1.0.2"}));
    assert_eq!((r.changed, r.unchanged), (1, 0));
    assert_eq!(row(&core, "Patch Mod").endorsed, Some(EndorseState::Yes));
    drop(target);
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}

/// Supervisor's finding (02.12): the sync writes only what the account's lists name (as MO2); mods
/// without marks that the lists do not name stay byte for byte.
#[test]
fn the_sync_writes_only_what_the_lists_name() {
    let f = build("marks-sync-quiet");
    let server = MockServer::start(MockConfig::default());
    server.set_endorsement(SSE, 266, Some("Endorsed"));
    server.set_tracked(SSE, 500, true);
    let (core, _target) = keyed(&f, &server, "quiet");
    let before = tree(&f.mods);
    let r = core.sync_nexus_marks().unwrap();
    assert_eq!((r.changed, r.message.as_str()), (2, "Сверено с Nexus: одобрено 1, отслеживается 1; изменено отметок: 2"));
    let after = tree(&f.mods);
    let changed: Vec<&String> = after.iter().filter(|(k, v)| before.get(*k) != Some(*v)).map(|(k, _)| k).collect();
    assert_eq!(changed, [r"Base Mod\meta.ini", r"Patch Mod\meta.ini"]);
    assert_eq!(before.len(), after.len());
    assert_eq!(String::from_utf8(meta(&f, "Base Mod")).unwrap(), BASE_META.replace("x7f)\r\n\r\n", "x7f)\r\nendorsed=1\r\n\r\n"));
    assert_eq!(String::from_utf8(meta(&f, "Patch Mod")).unwrap(), format!("{PATCH_META}endorsed=1\n"));
    // Rows the lists do not name keep «unknown».
    assert_eq!((row(&core, "Off Mod").endorsed, row(&core, "Off Mod").tracked), (None, None));
    assert_eq!((row(&core, "SKSE64").endorsed, row(&core, "SKSE64").tracked), (None, None));
    assert!(core.wait_background(Duration::from_secs(60)));
    drop(core);
    cleanup(&f);
}
