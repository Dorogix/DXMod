//! The translation search against the loopback mock (`crate::mock`): no real network, no real
//! key. The world is invented, shaped like the research's cases: a full-name translation, an
//! acronym-only name and a patch of another mod naming the acronym (under a framework with 90+
//! requirers), a long extra tail, a patch translation that requires only the original, a
//! translation of the sibling of a «… Lite» original, a framework with unrelated Russian
//! requirers, a Russian-titled translation found only through «requires», an owner's id that is
//! itself the translation, an id Nexus does not know.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use super::*;
use crate::ApiKey;
use crate::client::ClientConfig;
use crate::mock::{MockConfig, MockFile, MockMod, MockPage, MockServer};

const KEY: &str = "mock-api-key-0001";

fn client(s: &MockServer) -> NexusClient {
    NexusClient::new(
        ClientConfig {
            api_base: s.api_base.clone(),
            app_version: "0.1.0-test".into(),
        },
        ApiKey::parse(KEY).unwrap(),
    )
}

fn file(s: &MockServer, mod_id: i64, file_id: i64, name: &str, version: &str, category: i64) {
    s.add_file(MockFile {
        mod_id,
        file_id,
        name: name.into(),
        file_name: format!("{name}-{mod_id}-{file_id}.7z"),
        version: version.into(),
        category_id: category,
        data: vec![1u8; 3000],
    });
}

fn world(cfg: MockConfig) -> MockServer {
    let s = MockServer::start(cfg);
    let en = |id: i64, name: &str, version: &str| s.add_page(MockPage::english(id, name, version));
    let ru = |id: i64, name: &str, version: &str, at: &str| {
        s.add_page(MockPage::russian(id, name, version, at))
    };
    // A full-name translation with files (one removed).
    en(1001, "Arcanum Weave - A Magic Overhaul", "2.5.0");
    ru(
        2001,
        "Arcanum Weave - A Magic Overhaul RU",
        "1",
        "2026-08-28T10:00:00Z",
    );
    s.set_requirements(
        2001,
        &[(
            1001,
            "Arcanum Weave - A Magic Overhaul",
            "Требуется оригинал",
        )],
    );
    file(&s, 2001, 70011, "Arcanum Weave RU", "2.5.0", 1);
    file(&s, 2001, 70012, "Arcanum Weave RU old", "2.4.0", 4);
    file(&s, 2001, 70013, "Arcanum Weave RU broken", "2.5.0", 6);
    // A framework (92 requirers): an acronym-only translation and a patch of another mod.
    en(1002, "Unofficial Frostfall Edition Patch - UFEP", "4.3.9c");
    ru(2002, "UFEP RU 4.3.9c", "1", "2026-11-20T10:00:00Z");
    s.set_requirements(2002, &[(1002, "UFEP", "4.3.9c")]);
    ru(
        2003,
        "Thornwood - UFEP Patch (Russian)",
        "1.0",
        "2026-05-01T10:00:00Z",
    );
    en(3003, "Thornwood", "1.0");
    s.set_requirements(2003, &[(1002, "UFEP", ""), (3003, "Thornwood", "")]);
    for i in 0..90 {
        en(5000 + i, &format!("Plain Patch {i}"), "1.0");
        s.set_requirements(5000 + i, &[(1002, "UFEP", "")]);
    }
    // A long extra tail that requires only the original.
    en(1003, "Serene Dialogue Add-On", "4.4.0-RC3");
    ru(
        2004,
        "Serene Dialogue Add-On - Russian translation with fixed lines, new voice acting and extra scenes",
        "4.4.1",
        "2026-10-18T10:00:00Z",
    );
    s.set_requirements(
        2004,
        &[(1003, "Serene Dialogue Add-On", "для версии 4.4.1")],
    );
    // A patch translation that requires only the original.
    en(1004, "Herbalist - A Potion Overhaul", "1.3.9");
    ru(
        2005,
        "Herbalist - Food - Patches RU",
        "1.3.9",
        "2024-12-07T10:00:00Z",
    );
    s.set_requirements(2005, &[(1004, "Herbalist", "")]);
    // The translation of a sibling of a «… Lite» original.
    en(1005, "Romance Talk Overhaul Lite", "1.71SE");
    en(3005, "Romance Talk Overhaul - RTO SE", "2.0");
    ru(
        2006,
        "Romance Talk Overhaul - RTO SE - Russian",
        "2.0",
        "2026-01-10T10:00:00Z",
    );
    s.set_requirements(2006, &[(3005, "RTO SE", "")]);
    // A framework with unrelated Russian requirers (85 English + 1 Russian).
    en(1006, "SkyMenu", "6.9");
    for i in 0..85 {
        en(6000 + i, &format!("Plain Addition {i}"), "1.0");
        s.set_requirements(6000 + i, &[(1006, "SkyMenu", "")]);
    }
    ru(2011, "Better Bandits RU", "1.0", "2026-02-02T10:00:00Z");
    en(3011, "Better Bandits", "1.0");
    s.set_requirements(2011, &[(1006, "SkyMenu", ""), (3011, "Better Bandits", "")]);
    ru(2007, "SkyMenu - RU", "1", "2026-07-20T10:00:00Z");
    s.set_requirements(2007, &[(1006, "SkyMenu", "")]);
    file(&s, 2007, 70071, "SkyMenu 6 RU", "6.9", 1);
    ru(
        2010,
        "Weapon Pack for SkyMenu RU",
        "1.0",
        "2026-03-03T10:00:00Z",
    );
    en(3010, "Weapon Pack", "1.0");
    s.set_requirements(2010, &[(1006, "SkyMenu", ""), (3010, "Weapon Pack", "")]);
    // The owner's id is the translation's.
    en(1008, "Survival Pack", "3.0");
    ru(2008, "Survival Pack RU", "3.0", "2026-01-01T10:00:00Z");
    s.set_requirements(2008, &[(1008, "Survival Pack", "")]);
    // A Russian-titled translation found only through «requires».
    en(1009, "Northern Hearth", "1.1.1");
    ru(2009, "Северный очаг", "1.1.1", "2025-03-28T10:00:00Z");
    s.set_requirements(2009, &[(1009, "Northern Hearth", "1.1.1")]);
    en(4009, "Northern Hearth - Patch Collection", "1.0");
    s.set_requirements(4009, &[(1009, "Northern Hearth", "")]);
    // A v1-only mod (no language): an original without translations.
    s.add_mod(MockMod {
        mod_id: 1010,
        name: "Quiet Roads".into(),
        version: "2.0".into(),
        category_id: 1,
        author: "A".into(),
        summary: String::new(),
    });
    s
}

fn mods(ids: &[i64]) -> Vec<SearchMod> {
    ids.iter()
        .map(|&id| SearchMod {
            nexus_id: id,
            folders: vec![match id {
                1005 => "Romance Talk Overhaul".to_string(),
                _ => format!("Folder {id}"),
            }],
        })
        .collect()
}

const ALL: [i64; 10] = [1001, 1002, 1003, 1004, 1005, 1006, 2008, 9999, 1009, 1010];

struct Run {
    results: HashMap<i64, ModSearch>,
    order: Vec<i64>,
    requests: Vec<u32>,
    batches: usize,
    end: RunEnd,
}

fn go(src: &dyn GraphQlSource, ids: &[i64], max: u32, cancel: &AtomicBool) -> Run {
    let mut results = HashMap::new();
    let mut order = Vec::new();
    let mut requests = Vec::new();
    let mut batches = 0;
    let end = run(src, &mods(ids), max, cancel, &mut |e| match e {
        SearchEvent::Request { requests: n } => requests.push(n),
        SearchEvent::Result { nexus_id, result } => {
            order.push(nexus_id);
            results.insert(nexus_id, result);
        }
        SearchEvent::Batch => batches += 1,
    });
    Run {
        results,
        order,
        requests,
        batches,
        end,
    }
}

fn cand(r: &ModSearch, id: i64) -> &Candidate {
    r.candidates
        .iter()
        .find(|c| c.nexus_mod_id == id)
        .unwrap_or_else(|| panic!("no candidate {id} in {r:?}"))
}

#[test]
fn originals_names_requirers_and_files_in_four_requests() {
    let s = world(MockConfig::default());
    let c = client(&s);
    let r = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(r.end.stopped, None, "{:?}", r.end);
    assert_eq!(r.end.done, ALL.len());
    assert_eq!(
        r.end.requests, 4,
        "originals, names + requirer pages, Russian requirers, files"
    );
    assert_eq!(r.requests, [1, 2, 3, 4]);
    assert!(r.batches >= 2);
    let q = s.graphql_queries();
    assert_eq!(q.len(), 4);
    for text in &q {
        let cost = gql::estimate_text(text).expect("parses");
        assert!(cost <= gql::COMPLEXITY_TARGET, "{cost}: {text}");
        assert!(text.starts_with("query DxmodRu"));
    }
    assert!(q[0].contains(&format!("{{value: \"{}\"}}", gql::uid(1001))));
    // Requirer pages only for originals with 1..=80 requirers: never the frameworks.
    assert!(
        q[1].contains("r1001: mod(")
            && q[1].contains("r1009: mod(")
            && !q[1].contains("r1002:")
            && !q[1].contains("r1006:")
    );
    assert!(q[2].contains("q0_0: mods(") && q[2].contains(&gql::uid(2009).to_string()));
    assert!(q[3].contains("f2001: modFiles(modId: \"2001\", gameId: \"1704\")"));

    // Full name, files without the removed one, the version from the main file.
    let a = &r.results[&1001];
    assert_eq!(a.state, SearchState::Found);
    assert_eq!(
        a.original
            .as_ref()
            .map(|o| (o.title.as_str(), o.version.as_deref(), o.adult)),
        Some(("Arcanum Weave - A Magic Overhaul", Some("2.5.0"), false))
    );
    let t = cand(a, 2001);
    assert_eq!(
        (
            t.confidence,
            t.requires_original,
            t.for_version.as_deref(),
            t.version.as_deref()
        ),
        (Confidence::Translation, true, Some("2.5.0"), Some("1"))
    );
    assert_eq!(t.why, ["название как у оригинала", "требует оригинал"]);
    assert_eq!(
        t.url,
        "https://www.nexusmods.com/skyrimspecialedition/mods/2001"
    );
    let files = t.files.as_ref().unwrap();
    assert_eq!(
        files
            .iter()
            .map(|f| (f.file_id, f.category))
            .collect::<Vec<_>>(),
        [(70011, FileCategory::Main), (70012, FileCategory::Old)]
    );
    assert_eq!(
        (files[0].size_bytes, files[0].description.as_str()),
        (Some(3000), "Arcanum Weave RU Требуется оригинал")
    );
    assert!(
        files[0]
            .uploaded_at
            .as_deref()
            .is_some_and(|d| d.starts_with("2025-"))
    );
    // The acronym-only translation of the framework; the other mod's patch only «maybe».
    let f = &r.results[&1002];
    assert_eq!(f.state, SearchState::Found);
    assert_eq!(f.candidates[0].nexus_mod_id, 2002, "translation first");
    let u = cand(f, 2002);
    assert_eq!(
        (u.confidence, u.for_version.as_deref()),
        (Confidence::Translation, Some("4.3.9c"))
    );
    assert_eq!(cand(f, 2003).confidence, Confidence::Maybe);
    // The long tail with the requirement; its version from the requirement notes.
    let l = cand(&r.results[&1003], 2004);
    assert_eq!(
        (l.confidence, l.for_version.as_deref()),
        (Confidence::Translation, Some("4.4.1"))
    );
    // The patch translation.
    let h = &r.results[&1004];
    assert_eq!(h.state, SearchState::Maybe);
    assert_eq!(cand(h, 2005).why[0], "похоже на перевод патча");
    // The sibling's translation (found through the folder name key).
    let rto = &r.results[&1005];
    assert_eq!(rto.state, SearchState::Maybe);
    assert_eq!(
        cand(rto, 2006).why[0],
        "у оригинала в названии «Lite», у этого мода — нет"
    );
    // The framework: its unrelated Russian requirer is not searched; by name a translation and a maybe.
    let m = &r.results[&1006];
    assert_eq!(m.state, SearchState::Found);
    assert!(m.candidates.iter().all(|c| c.nexus_mod_id != 2011), "{m:?}");
    assert_eq!(cand(m, 2007).confidence, Confidence::Translation);
    assert_eq!(cand(m, 2007).for_version.as_deref(), Some("6.9"));
    assert_eq!(cand(m, 2010).confidence, Confidence::Maybe);
    // The owner's id is a translation.
    let n = &r.results[&2008];
    assert_eq!(n.state, SearchState::NotOriginal);
    assert_eq!(
        n.note.as_deref(),
        Some(
            "В meta.ini id перевода «Survival Pack RU» (Russian); оригинал — мод 1008 «Survival Pack»"
        )
    );
    assert!(n.candidates.is_empty());
    // Unknown.
    let e = &r.results[&9999];
    assert_eq!(
        (e.state, e.note.as_deref()),
        (
            SearchState::Error,
            Some(
                "Nexus не знает мод 9999 — проверьте номер в meta.ini: у Skyrim SE такого мода нет"
            )
        )
    );
    // Found only through «requires».
    let nh = &r.results[&1009];
    assert_eq!(nh.state, SearchState::Maybe);
    let x = cand(nh, 2009);
    assert_eq!(x.why, ["требует оригинал", "найден по связи «требует»"]);
    assert_eq!(x.for_version.as_deref(), Some("1.1.1"));
    assert!(x.files.as_ref().is_some_and(|f| f.is_empty()));
    assert!(
        nh.candidates.iter().all(|c| c.nexus_mod_id != 4009),
        "English requirers are no candidates"
    );
    // No translation at all.
    assert_eq!(r.results[&1010].state, SearchState::None);
    // The not-original and unknown results come first (right after the originals check).
    assert_eq!(&r.order[..2], [2008, 9999]);
}

#[test]
fn the_budget_stops_a_run_and_the_next_one_goes_on() {
    let s = world(MockConfig::default());
    let c = client(&s);
    // 3 requests: the originals check, then no batch fits the 2 left.
    let first = go(&c, &ALL, 3, &AtomicBool::new(false));
    assert_eq!(first.end.stopped, Some(Stop::Budget));
    assert_eq!(first.end.requests, 1);
    let mut done: Vec<i64> = first.results.keys().copied().collect();
    done.sort_unstable();
    assert_eq!(done, [2008, 9999]);
    // A budget of 1: nothing is asked.
    let none = go(&c, &ALL, 1, &AtomicBool::new(false));
    assert_eq!(
        (none.end.requests, none.end.done, none.end.stopped.clone()),
        (0, 0, Some(Stop::Budget))
    );
    // The rest in a second run.
    let rest: Vec<i64> = ALL
        .iter()
        .copied()
        .filter(|id| !first.results.contains_key(id))
        .collect();
    let second = go(&c, &rest, RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(second.end.stopped, None);
    assert_eq!(second.end.done, rest.len());
    // Many originals: batches of 30 within the budget, then «нажмите ещё раз».
    let s2 = MockServer::start(MockConfig::default());
    for i in 0..100 {
        s2.add_page(MockPage::english(
            10_000 + i,
            &format!("Quiet Valley Number{i}"),
            "1.0",
        ));
    }
    let c2 = client(&s2);
    let ids: Vec<i64> = (0..100).map(|i| 10_000 + i).collect();
    let big = go(&c2, &ids, 8, &AtomicBool::new(false));
    assert_eq!(big.end.stopped, Some(Stop::Budget));
    assert!(big.end.requests <= 8);
    assert!(big.end.done > 0 && big.end.done < 100, "{}", big.end.done);
    assert!(big.results.values().all(|r| r.state == SearchState::None));
}

#[test]
fn a_429_stops_the_run_and_the_pause_keeps_the_next_one_from_asking() {
    let s = world(MockConfig {
        graphql_429_after: Some(1),
        retry_after: Some(120),
        ..MockConfig::default()
    });
    let c = client(&s);
    let r = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(r.end.stopped, Some(Stop::RateLimit(Some(120))));
    assert_eq!(r.end.requests, 2);
    let mut done: Vec<i64> = r.results.keys().copied().collect();
    done.sort_unstable();
    assert_eq!(done, [2008, 9999], "only what the originals check finished");
    let asked = s.graphql_queries().len();
    let again = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert!(
        matches!(again.end.stopped, Some(Stop::RateLimit(Some(w))) if w > 0 && w <= 120),
        "{:?}",
        again.end
    );
    assert_eq!(again.end.requests, 0);
    assert_eq!(
        s.graphql_queries().len(),
        asked,
        "nothing left during the pause"
    );
}

#[test]
fn a_query_refused_as_too_complex_is_split() {
    let s = world(MockConfig {
        max_complexity: 4_000,
        ..MockConfig::default()
    });
    let c = client(&s);
    let r = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(r.end.stopped, None, "{:?}", r.end);
    assert_eq!(r.end.done, ALL.len());
    assert!(r.end.requests > 4, "{}", r.end.requests);
    assert_eq!(r.results[&1001].state, SearchState::Found);
    assert_eq!(r.results[&1009].state, SearchState::Maybe);
    let refused = s
        .graphql_queries()
        .iter()
        .filter(|q| gql::estimate_text(q).is_some_and(|c| c > 4_000))
        .count();
    assert!(refused >= 1);
}

#[test]
fn low_rate_limits_and_a_stop_end_the_run() {
    let s = world(MockConfig {
        daily_remaining: 60,
        hourly_remaining: 10,
        ..MockConfig::default()
    });
    let c = client(&s);
    let r = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert!(
        matches!(r.end.stopped, Some(Stop::LowRate(_))),
        "{:?}",
        r.end
    );
    assert_eq!(
        r.end.requests, 1,
        "the first answer told how few requests are left"
    );
    let s = world(MockConfig::default());
    let c = client(&s);
    let r = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(true));
    assert_eq!(
        (r.end.stopped, r.end.requests, r.end.done),
        (Some(Stop::Cancelled), 0, 0)
    );
    assert!(s.graphql_queries().is_empty());
}

/// A fake source: an answer without data stops the run with the error.
struct Broken;
impl GraphQlSource for Broken {
    fn graphql(&self, _: &str, _: &str) -> crate::Result<crate::client::GraphQlAnswer> {
        Ok(crate::client::GraphQlAnswer {
            data: serde_json::Value::Null,
            errors: vec![crate::client::GraphQlError {
                message: "Field 'x' doesn't exist".into(),
                code: None,
                alias: None,
            }],
        })
    }
    fn rate_limits(&self) -> crate::client::RateLimits {
        Default::default()
    }
    fn paused_for(&self, _: i64) -> Option<u64> {
        None
    }
}

#[test]
fn an_unreadable_answer_stops_with_the_error_and_a_wrong_key_too() {
    let r = go(&Broken, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(
        r.end.stopped,
        Some(Stop::Error(NexusError::BadResponse(
            "Field 'x' doesn't exist".into()
        )))
    );
    assert_eq!(r.end.done, 0);
    let s = world(MockConfig::default());
    let wrong = NexusClient::new(
        ClientConfig {
            api_base: s.api_base.clone(),
            app_version: "t".into(),
        },
        ApiKey::parse("wrong-key-0002").unwrap(),
    );
    let r = go(&wrong, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(r.end.stopped, Some(Stop::Error(NexusError::InvalidKey)));
}

/// More than 80 Russian mods among the requirers of a batch: every page is read.
#[test]
fn russian_requirers_past_one_page_are_paged() {
    let s = MockServer::start(MockConfig::default());
    s.add_page(MockPage::english(1101, "Quiet Hamlets", "1.0"));
    s.add_page(MockPage::english(1102, "Loud Harbors", "1.0"));
    for i in 0..60 {
        s.add_page(MockPage::russian(
            7100 + i,
            &format!("Тихая деревня {i}"),
            "1.0",
            "2026-01-01T00:00:00Z",
        ));
        s.set_requirements(7100 + i, &[(1101, "Quiet Hamlets", "")]);
        s.add_page(MockPage::russian(
            7200 + i,
            &format!("Шумная гавань {i}"),
            "1.0",
            "2026-01-01T00:00:00Z",
        ));
        s.set_requirements(7200 + i, &[(1102, "Loud Harbors", "")]);
    }
    let c = client(&s);
    let r = go(&c, &[1101, 1102], RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(r.end.stopped, None, "{:?}", r.end);
    assert_eq!(r.results[&1101].candidates.len(), 60);
    assert_eq!(r.results[&1102].candidates.len(), 60);
    let q = s.graphql_queries();
    assert!(
        q.iter()
            .any(|t| t.contains("q0_80: mods(") && t.contains("offset: 80")),
        "the second page"
    );
}

/// A failed alias makes its mod an `error` (never cached), never a partial result.
#[test]
fn a_failed_alias_is_an_error_of_its_mods_and_a_failed_language_answer_stops() {
    for (alias, id, why) in [
        ("n1001", 1001, "поиск по названию"),
        ("r1009", 1009, "список зависимых модов"),
        ("q0_0", 1009, "русские среди зависимых модов"),
        ("f2001", 1001, "файлы мода 2001"),
    ] {
        let s = world(MockConfig {
            fail_aliases: vec![alias.to_string()],
            ..MockConfig::default()
        });
        let c = client(&s);
        let r = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
        assert_eq!(r.end.stopped, None, "{alias}: {:?}", r.end);
        let e = &r.results[&id];
        assert_eq!(e.state, SearchState::Error, "{alias}: {e:?}");
        assert!(
            e.note
                .as_deref()
                .is_some_and(|n| n.starts_with(&format!("Nexus не ответил по моду {id}: {why}"))),
            "{alias}: {e:?}"
        );
        assert_eq!(
            r.results[&1003].state,
            SearchState::Found,
            "{alias}: the others are fine"
        );
    }
    let s = world(MockConfig {
        fail_aliases: vec!["ru".into()],
        ..MockConfig::default()
    });
    let c = client(&s);
    let r = go(&c, &ALL, RUN_REQUESTS, &AtomicBool::new(false));
    assert!(
        matches!(&r.end.stopped, Some(Stop::Error(NexusError::BadResponse(m))) if m.starts_with("язык модов не получен")),
        "{:?}",
        r.end
    );
    assert!(
        r.results.is_empty(),
        "nothing told apart without the language"
    );
}

/// The original of an owner's Russian id: the requirement that fits its title, else none.
#[test]
fn a_russian_owner_id_names_the_fitting_requirement_or_none() {
    let s = world(MockConfig::default());
    s.add_page(MockPage::russian(
        2020,
        "Hidden Quests of Skyrim - Russian",
        "1.0",
        "2026-01-01T00:00:00Z",
    ));
    s.set_requirements(
        2020,
        &[
            (22854, "powerofthree's Papyrus Extender", ""),
            (1020, "Hidden Quests of Skyrim", ""),
        ],
    );
    s.add_page(MockPage::russian(
        2021,
        "Tavern Songs RU",
        "1.0",
        "2026-01-01T00:00:00Z",
    ));
    s.set_requirements(2021, &[(22854, "powerofthree's Papyrus Extender", "")]);
    let c = client(&s);
    let r = go(&c, &[2020, 2021], RUN_REQUESTS, &AtomicBool::new(false));
    assert_eq!(
        r.results[&2020].note.as_deref(),
        Some(
            "В meta.ini id перевода «Hidden Quests of Skyrim - Russian» (Russian); оригинал — мод 1020 «Hidden Quests of Skyrim»"
        )
    );
    assert_eq!(
        r.results[&2021].note.as_deref(),
        Some("В meta.ini id перевода «Tavern Songs RU» (Russian); оригинал не определён")
    );
}

fn paging_world(cfg: MockConfig) -> MockServer {
    let s = MockServer::start(cfg);
    s.add_page(MockPage::english(1101, "Quiet Hamlets", "1.0"));
    s.add_page(MockPage::english(1102, "Loud Harbors", "1.0"));
    for i in 0..60 {
        s.add_page(MockPage::russian(
            7100 + i,
            &format!("Тихая деревня {i}"),
            "1.0",
            "2026-01-01T00:00:00Z",
        ));
        s.set_requirements(7100 + i, &[(1101, "Quiet Hamlets", "")]);
        s.add_page(MockPage::russian(
            7200 + i,
            &format!("Шумная гавань {i}"),
            "1.0",
            "2026-01-01T00:00:00Z",
        ));
        s.set_requirements(7200 + i, &[(1102, "Loud Harbors", "")]);
    }
    s
}

/// A later page that fails, or that the budget cannot afford, ends the paging with a note; the
/// batch is kept.
#[test]
fn later_pages_that_fail_or_do_not_fit_end_the_paging_with_a_note() {
    for (cfg, max) in [
        (
            MockConfig {
                fail_aliases: vec!["q0_80".into()],
                ..MockConfig::default()
            },
            RUN_REQUESTS,
        ),
        (MockConfig::default(), 4),
    ] {
        let s = paging_world(cfg);
        let c = client(&s);
        let r = go(&c, &[1101, 1102], max, &AtomicBool::new(false));
        assert_eq!(r.end.stopped, None, "{:?}", r.end);
        assert!(r.end.requests <= max);
        for id in [1101, 1102] {
            let m = &r.results[&id];
            assert_eq!(m.state, SearchState::Maybe, "{m:?}");
            assert!(
                m.note
                    .as_deref()
                    .is_some_and(|n| n.contains("часть не проверена")),
                "{m:?}"
            );
        }
        assert_eq!(r.results[&1101].candidates.len(), 60);
        assert_eq!(r.results[&1102].candidates.len(), 20, "only the first page");
    }
}
