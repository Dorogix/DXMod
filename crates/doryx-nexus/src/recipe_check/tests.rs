//! The recipe check against the loopback mock (`crate::mock`) and a canned fake source: no real
//! network, no real key. Invented pages: one with a main, an old, an archived and a removed file, a
//! file without a size, an empty version, an 18+ page, a hidden page, ids Nexus does not return.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;

use super::*;
use crate::ApiKey;
use crate::client::{ClientConfig, GraphQlAnswer, GraphQlError, NexusClient, RateLimits};
use crate::mock::{MockConfig, MockFile, MockPage, MockServer, file_date, sqid};

const KEY: &str = "mock-api-key-0001";

fn client_with(s: &MockServer, key: &str) -> NexusClient {
    NexusClient::new(
        ClientConfig {
            api_base: s.api_base.clone(),
            app_version: "0.1.0-test".into(),
        },
        ApiKey::parse(key).unwrap(),
    )
}

fn client(s: &MockServer) -> NexusClient {
    client_with(s, KEY)
}

fn file(s: &MockServer, mod_id: i64, file_id: i64, name: &str, version: &str, category: i64) {
    s.add_file(MockFile {
        mod_id,
        file_id,
        name: name.into(),
        file_name: format!("{name}-{mod_id}-{}.7z", file_date(file_id)),
        version: version.into(),
        category_id: category,
        data: vec![1u8; 3000],
    });
}

/// `n` pages from `first`, one main file each (file id = page id × 10).
fn many(s: &MockServer, first: i64, n: i64) -> Vec<i64> {
    for id in first..first + n {
        s.add_page(MockPage::english(id, &format!("Page {id}"), "1.0"));
        file(s, id, id * 10, &format!("File {id}"), "1.0", 1);
    }
    (first..first + n).collect()
}

struct Got {
    pages: BTreeMap<i64, PageAnswer>,
    failed: BTreeMap<i64, String>,
    requests: Vec<u32>,
    batches: usize,
    end: CheckEnd,
}

fn go(src: &dyn GraphQlSource, ids: &[i64], max: u32, cancel: &AtomicBool) -> Got {
    let (mut pages, mut failed) = (BTreeMap::new(), BTreeMap::new());
    let (mut requests, mut batches) = (Vec::new(), 0);
    let end = run(src, ids, max, cancel, &mut |e| match e {
        CheckEvent::Request { requests: n } => requests.push(n),
        CheckEvent::Page { mod_id, answer } => {
            assert!(pages.insert(mod_id, answer).is_none(), "{mod_id} answered twice");
        }
        CheckEvent::Failed { mod_id, error } => {
            assert!(failed.insert(mod_id, error).is_none(), "{mod_id} failed twice");
        }
        CheckEvent::Batch => batches += 1,
    });
    assert_eq!((end.done, end.failed), (pages.len(), failed.len()));
    assert_eq!(requests, (1..=end.requests).collect::<Vec<_>>());
    Got {
        pages,
        failed,
        requests,
        batches,
        end,
    }
}

fn check(src: &dyn GraphQlSource, ids: &[i64]) -> Got {
    go(src, ids, RUN_REQUESTS, &AtomicBool::new(false))
}

fn world(cfg: MockConfig) -> MockServer {
    let s = MockServer::start(MockConfig {
        null_sizes: vec![5003],
        page_status: [(1004, "hidden".to_string())].into(),
        ..cfg
    });
    let en = |id: i64, name: &str| s.add_page(MockPage::english(id, name, "1.0"));
    en(1001, "Sky Widgets &amp; Co");
    file(&s, 1001, 5001, "Sky Widgets", "2.0", 1);
    file(&s, 1001, 5002, "Sky Widgets", "1.0", 4);
    file(&s, 1001, 5003, "Sky Widgets", "", 7);
    file(&s, 1001, 5004, "Sky Widgets", "0.8", 6);
    file(&s, 1001, 5005, "Sky Widgets - Extra", "2.0", 9);
    en(1002, "Lantern Cinematics");
    for (id, cat) in [(5011, 2), (5012, 3), (5013, 5)] {
        file(&s, 1002, id, "Lantern", "1.1", cat);
    }
    s.add_page(MockPage {
        adult: true,
        ..MockPage::english(1003, "Evening Wear", "1.0")
    });
    en(1004, "Hidden Page");
    file(&s, 1004, 5041, "Hidden", "1.0", 1);
    s
}

#[test]
fn pages_and_files_of_every_kind_in_two_requests() {
    let s = world(MockConfig::default());
    let c = client(&s);
    let r = check(&c, &[1001, 1002, 0, 1003, 1004, 9999, 1001, -5]);
    assert_eq!(r.end, CheckEnd { requests: 2, done: 5, failed: 0, stopped: None });
    assert_eq!((r.batches, r.requests.len()), (1, 2));
    let a = &r.pages[&1001];
    assert_eq!(
        a.page,
        Some(PageInfo { name: "Sky Widgets & Co".into(), status: Some("published".into()), adult: false })
    );
    assert_eq!(
        a.files[0],
        PageFile {
            file_id: 5001,
            name: "Sky Widgets".into(),
            version: Some("2.0".into()),
            kind: FileKind::Main,
            date: Some(file_date(5001)),
            uri: format!("Sky Widgets-1001-{}.7z", file_date(5001)),
            sqid: Some(sqid(5001)),
            bytes: Some(3000),
        }
    );
    let kinds: Vec<(i64, FileKind)> = a.files.iter().map(|f| (f.file_id, f.kind)).collect();
    assert_eq!(
        kinds,
        [(5001, FileKind::Main), (5002, FileKind::Old), (5003, FileKind::Archived), (5004, FileKind::Removed), (5005, FileKind::Other)]
    );
    assert_eq!((a.files[2].version.as_deref(), a.files[2].bytes), (None, None), "an empty version, a null size");
    let kinds: Vec<FileKind> = r.pages[&1002].files.iter().map(|f| f.kind).collect();
    assert_eq!(kinds, [FileKind::Update, FileKind::Optional, FileKind::Misc]);
    // 18+ without files; hidden: its files are not asked; not returned: gone.
    assert!(r.pages[&1003].page.as_ref().unwrap().adult && r.pages[&1003].files.is_empty());
    let hidden = &r.pages[&1004];
    assert!(!hidden.page.as_ref().unwrap().is_published() && hidden.files.is_empty());
    assert_eq!(r.pages[&9999], PageAnswer { page: None, files: Vec::new() });
    let q = s.graphql_queries();
    assert!(q[0].starts_with("query DxmodRecipePages") && q[1].starts_with("query DxmodRecipeFiles"));
    assert!(q[0].contains(&gql::uid(9999).to_string()) && q[0].contains("count: 5"), "each id once: {}", q[0]);
    assert!(q[1].contains("f1001: modFiles(modId: \"1001\", gameId: \"1704\")"));
    assert!(!q[1].contains("f1004") && !q[1].contains("f9999"), "{}", q[1]);
    for text in &q {
        assert!(gql::estimate_text(text).unwrap() <= gql::COMPLEXITY_TARGET);
    }
    // Nothing to ask: nothing sent.
    let none = check(&c, &[]);
    assert_eq!(none.end, CheckEnd { requests: 0, done: 0, failed: 0, stopped: None });
    assert_eq!(s.graphql_queries().len(), 2);
}

#[test]
fn categories_by_number_and_by_name() {
    for (id, kind, name) in [
        (Some(1), FileKind::Main, "main"),
        (Some(2), FileKind::Update, "update"),
        (Some(3), FileKind::Optional, "optional"),
        (Some(4), FileKind::Old, "old"),
        (Some(5), FileKind::Misc, "misc"),
        (Some(6), FileKind::Removed, "removed"),
        (Some(7), FileKind::Archived, "archived"),
        (Some(8), FileKind::Other, "other"),
        (None, FileKind::Other, "other"),
    ] {
        assert_eq!((FileKind::of(id), kind.name()), (kind, name));
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(name));
        assert_eq!(serde_json::from_value::<FileKind>(json!(name)).unwrap(), kind);
    }
    assert_eq!(serde_json::from_value::<FileKind>(json!("brand-new")).unwrap(), FileKind::Other);
    assert!(FileKind::Archived.is_gone() && FileKind::Removed.is_gone() && !FileKind::Old.is_gone());
}

#[test]
fn the_packing_and_the_estimate() {
    let (p, f) = (pages(&[1; 80]).cost, files(266).cost);
    println!("costs: pages of 80 {p}, files {f} ({} per request)", files_per_request());
    assert_eq!((p, f, files_per_request()), (641, 300, 26));
    // A batch fills its file requests; the last one takes what is left.
    assert_eq!(batch(200, 40, 80, 26), 78);
    assert_eq!(batch(80, 40, 80, 26), 80);
    assert_eq!(batch(5, 40, 80, 26), 5);
    assert_eq!(batch(200, 3, 80, 26), 52);
    assert_eq!(batch(200, 2, 80, 26), 26);
    assert_eq!(batch(200, 1, 80, 26), 0, "the pages alone are worth nothing");
    assert_eq!(batch(200, 0, 80, 26), 0);
    assert_eq!(batch(200, 40, 10, 26), 10);
    assert_eq!(batch(200, 40, 80, 1), 39, "a page of files per request");
    assert_eq!(batch(0, 40, 80, 26), 0);
    for (n, want) in [(0, 0), (1, 2), (26, 2), (27, 3), (47, 3), (78, 4), (80, 5), (81, 6), (780, 40), (2700, 139)] {
        assert_eq!(requests_needed(n), want, "{n} pages");
    }
}

#[test]
fn the_budget_stops_a_run_and_the_next_one_goes_on() {
    let s = MockServer::start(MockConfig::default());
    let ids = many(&s, 2000, 200);
    let c = client(&s);
    let first = go(&c, &ids, 6, &AtomicBool::new(false));
    // 78 pages in four requests, then 26 in two.
    assert_eq!((first.end.requests, first.end.done, first.end.stopped.clone()), (6, 104, Some(Stop::Budget)));
    assert_eq!(first.batches, 2);
    assert_eq!(first.pages.keys().copied().collect::<Vec<_>>(), ids[..104].to_vec());
    let rest: Vec<i64> = ids.iter().copied().filter(|id| !first.pages.contains_key(id)).collect();
    let second = check(&c, &rest);
    assert_eq!((second.end.done, second.end.stopped.clone()), (96, None));
    assert_eq!(second.end.requests, requests_needed(96));
    // A budget of one asks nothing.
    let none = go(&c, &ids, 1, &AtomicBool::new(false));
    assert_eq!(none.end, CheckEnd { requests: 0, done: 0, failed: 0, stopped: Some(Stop::Budget) });
    // The estimate of everything is what a run needs.
    let s = MockServer::start(MockConfig::default());
    let ids = many(&s, 2000, 170);
    let all = check(&client(&s), &ids);
    assert_eq!((all.end.requests, all.end.done), (requests_needed(170), 170));
}

#[test]
fn a_failed_or_damaged_alias_does_not_lose_the_others() {
    // An alias without data, one with an error inside its data.
    let s = MockServer::start(MockConfig {
        fail_aliases: vec!["f2001".into()],
        nested_aliases: vec!["f2003".into()],
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 5);
    let r = check(&client(&s), &ids);
    assert_eq!((r.end.requests, r.end.stopped.clone()), (2, None));
    assert_eq!(r.pages.keys().copied().collect::<Vec<_>>(), [2000, 2002, 2004]);
    assert_eq!(
        r.failed,
        [(2001, "Internal server error".to_string()), (2003, "Internal server error".to_string())].into()
    );
    // An error inside the list of pages: a page missing from it is not gone.
    let s = MockServer::start(MockConfig {
        nested_aliases: vec!["p".into()],
        ..MockConfig::default()
    });
    let mut ids = many(&s, 2000, 3);
    ids.push(9999);
    let r = check(&client(&s), &ids);
    assert_eq!(r.pages.keys().copied().collect::<Vec<_>>(), [2000, 2001]);
    assert_eq!(r.failed.keys().copied().collect::<Vec<_>>(), [2002, 9999], "never «gone» by half an answer");
    // No list of pages at all: the run ends, nothing is kept.
    let s = MockServer::start(MockConfig {
        fail_aliases: vec!["p".into()],
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 100);
    let r = check(&client(&s), &ids);
    assert_eq!((r.end.requests, r.end.done, r.end.failed), (1, 0, 0));
    assert_eq!(r.end.stopped, Some(Stop::Error(NexusError::BadResponse("Internal server error".into()))));
}

#[test]
fn an_error_that_takes_the_whole_answer_costs_one_more_request() {
    let s = MockServer::start(MockConfig {
        null_aliases: vec!["f2001".into()],
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 5);
    let r = check(&client(&s), &ids);
    assert_eq!((r.end.requests, r.end.done, r.end.stopped.clone()), (3, 4, None));
    assert_eq!(r.failed.keys().copied().collect::<Vec<_>>(), [2001]);
    // Again and again: the run ends instead of asking on.
    let s = MockServer::start(MockConfig {
        null_aliases: (2000..2020).map(|i| format!("f{i}")).collect(),
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 20);
    let r = check(&client(&s), &ids);
    assert_eq!((r.end.requests, r.end.done, r.end.failed), (7, 0, 5));
    assert!(matches!(r.end.stopped, Some(Stop::Error(NexusError::BadResponse(_)))));
}

#[test]
fn a_query_refused_as_too_complex_is_halved_and_stays_small() {
    // Files of at most 13 pages per request (300 each).
    let s = MockServer::start(MockConfig {
        max_complexity: 4_000,
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 60);
    let r = check(&client(&s), &ids);
    assert_eq!((r.end.done, r.end.stopped.clone()), (60, None));
    // The pages, one refused (26), then 13 + 13 + 13 + 13 + 8.
    assert_eq!(r.end.requests, 1 + 1 + 5);
    // Not even one page fits: each fails by itself.
    let s = MockServer::start(MockConfig {
        max_complexity: 200,
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 2);
    let r = check(&client(&s), &ids);
    assert_eq!((r.end.requests, r.end.done, r.end.stopped.clone()), (4, 0, None));
    assert_eq!(r.failed[&2001], TOO_COMPLEX);
    // The list of pages itself too complex.
    let s = MockServer::start(MockConfig {
        max_complexity: 400,
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 80);
    let r = check(&client(&s), &ids);
    assert_eq!(r.end.stopped, Some(Stop::Budget));
    assert!(r.end.done > 0 && r.end.failed == 0, "{:?}", r.end);
    // The budget holds while a query is being halved; what was answered stays.
    let s = MockServer::start(MockConfig {
        max_complexity: 4_000,
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 60);
    let r = go(&client(&s), &ids, 4, &AtomicBool::new(false));
    assert_eq!((r.end.requests, r.end.done, r.end.stopped.clone()), (4, 26, Some(Stop::Budget)));
}

#[test]
fn limits_a_pause_a_stop_and_a_refused_key_keep_what_was_answered() {
    // A 429 in the middle: the first batch stays; the pause after it sends nothing.
    let s = MockServer::start(MockConfig {
        graphql_429_after: Some(5),
        retry_after: Some(120),
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 160);
    let c = client(&s);
    let r = check(&c, &ids);
    assert_eq!((r.end.requests, r.end.done, r.end.stopped.clone()), (6, 78, Some(Stop::RateLimit(Some(120)))));
    let again = check(&c, &ids[78..]);
    assert_eq!((again.end.requests, again.end.done), (0, 0));
    assert!(matches!(again.end.stopped, Some(Stop::RateLimit(Some(_)))));
    assert_eq!(s.graphql_queries().len(), 6);
    // Low rate limits: the first answer says so.
    let s = world(MockConfig {
        daily_remaining: 60,
        hourly_remaining: 10,
        ..MockConfig::default()
    });
    let r = check(&client(&s), &[1001, 1002, 9999]);
    assert_eq!((r.end.requests, r.end.done), (1, 1), "the gone page is answered, the files are not");
    assert!(matches!(r.end.stopped, Some(Stop::LowRate(_))));
    // A stop: before the first request, and during one (that answer is still read).
    let s = MockServer::start(MockConfig {
        graphql_delay: Duration::from_millis(80),
        ..MockConfig::default()
    });
    let ids = many(&s, 2000, 100);
    let c = client(&s);
    let r = go(&c, &ids, RUN_REQUESTS, &AtomicBool::new(true));
    assert_eq!(r.end, CheckEnd { requests: 0, done: 0, failed: 0, stopped: Some(Stop::Cancelled) });
    let flag = AtomicBool::new(false);
    let mut done = 0;
    let end = run(&c, &ids, RUN_REQUESTS, &flag, &mut |e| match e {
        CheckEvent::Request { requests: 2 } => flag.store(true, Ordering::SeqCst),
        CheckEvent::Page { .. } => done += 1,
        _ => {}
    });
    assert_eq!((end.requests, end.done, done, end.stopped), (2, 26, 26, Some(Stop::Cancelled)));
    // A refused key; no server.
    let wrong = client_with(&s, "wrong-key-0002");
    let r = check(&wrong, &ids);
    assert_eq!((r.end.requests, r.end.stopped.clone()), (1, Some(Stop::Error(NexusError::InvalidKey))));
    let gone = {
        let s = MockServer::start(MockConfig::default());
        client(&s)
    };
    let r = check(&gone, &ids);
    assert!(matches!(r.end.stopped, Some(Stop::Error(_))), "{:?}", r.end);
}

/// A source with canned data per alias.
struct Canned {
    data: serde_json::Value,
    errors: Vec<GraphQlError>,
    sent: Mutex<Vec<String>>,
}

impl GraphQlSource for Canned {
    fn graphql(&self, query: &str, what: &str) -> crate::Result<GraphQlAnswer> {
        assert_eq!(what, "список файлов");
        self.sent.lock().unwrap().push(query.to_string());
        let mut data = serde_json::Map::new();
        for f in gql::parse(query).unwrap() {
            data.insert(f.key().to_string(), self.data[f.key()].clone());
        }
        Ok(GraphQlAnswer {
            data: serde_json::Value::Object(data),
            errors: self.errors.clone(),
        })
    }
    fn rate_limits(&self) -> RateLimits {
        RateLimits::default()
    }
    fn paused_for(&self, _now: i64) -> Option<u64> {
        None
    }
}

fn canned(data: serde_json::Value) -> Canned {
    Canned {
        data,
        errors: Vec::new(),
        sent: Mutex::new(Vec::new()),
    }
}

#[test]
fn answers_that_are_not_whole_are_never_kept() {
    let node = |id: i64, adult: serde_json::Value| json!({"modId": id, "name": format!("Page {id}"), "status": "published", "adultContent": adult});
    // A page without its adult flag, a file list that is no list; a page Nexus counts but does not
    // list, asked once more by itself: gone.
    let c = canned(json!({
        "p": {"totalCount": 4, "nodes": [node(1, json!(false)), node(2, json!(null)), node(3, json!(true))]},
        "f1": null,
        "f3": [
            {"fileId": "77", "name": "Odd", "version": " ", "categoryId": "7", "date": "1700000000", "uri": "odd.7z", "sqid": null, "sizeInBytes": "-1"},
            {"fileId": null, "name": "no id"},
        ],
    }));
    let r = check(&c, &[1, 2, 3, 4]);
    assert_eq!(r.end.stopped, None);
    assert_eq!(
        r.failed,
        [(1, "пустой ответ".to_string()), (2, "ответ неполный: нет отметки 18+".to_string())].into()
    );
    assert_eq!((r.end.requests, &r.pages[&4].page), (3, &None));
    let sent = c.sent.lock().unwrap().clone();
    assert!(sent[1].contains(&gql::uid(4).to_string()) && !sent[1].contains(&gql::uid(3).to_string()), "{}", sent[1]);
    let f = &r.pages[&3].files;
    assert_eq!(f.len(), 1, "a file without an id is no file");
    assert_eq!(
        (f[0].file_id, f[0].version.as_deref(), f[0].kind, f[0].date, f[0].sqid.as_deref(), f[0].bytes),
        (77, None, FileKind::Archived, Some(1_700_000_000), None, None)
    );
    // Every page Nexus counts is there: the missing one is gone at once.
    let c = canned(json!({"p": {"totalCount": 1, "nodes": [node(1, json!(false))]}, "f1": []}));
    let r = check(&c, &[1, 4]);
    assert_eq!((r.end.requests, &r.pages[&4].page), (2, &None));
    assert!(r.pages[&1].page.is_some() && r.pages[&1].files.is_empty());
    // A file list that is an object.
    let c = canned(json!({"p": {"totalCount": 1, "nodes": [node(1, json!(false))]}, "f1": {"x": 1}}));
    assert_eq!(check(&c, &[1]).failed[&1], "ответ неполный");
    // A list of pages that is no list: the run ends.
    let c = canned(json!({"p": {"totalCount": 1}}));
    let r = check(&c, &[1]);
    assert!(matches!(&r.end.stopped, Some(Stop::Error(NexusError::BadResponse(m))) if m == "ответ неполный"));
    assert_eq!(c.sent.lock().unwrap().len(), 1);
}

/// A source that lists at most `cap` pages per answer (every page asked for is there).
struct Short {
    cap: usize,
}

impl GraphQlSource for Short {
    fn graphql(&self, query: &str, _what: &str) -> crate::Result<GraphQlAnswer> {
        let mut data = serde_json::Map::new();
        for f in gql::parse(query).unwrap() {
            let v = if f.key() == "p" {
                let ids: Vec<i64> = f.args["filter"]["filter"][0]["id"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|x| gql::mod_of_uid(x["value"].as_str()?.parse().ok()?))
                    .collect();
                let nodes: Vec<serde_json::Value> = ids
                    .iter()
                    .take(self.cap)
                    .map(|id| json!({"modId": id, "name": "P", "status": "published", "adultContent": false}))
                    .collect();
                json!({"totalCount": ids.len(), "nodes": nodes})
            } else {
                json!([])
            };
            data.insert(f.key().to_string(), v);
        }
        Ok(GraphQlAnswer {
            data: serde_json::Value::Object(data),
            errors: Vec::new(),
        })
    }
    fn rate_limits(&self) -> RateLimits {
        RateLimits::default()
    }
    fn paused_for(&self, _now: i64) -> Option<u64> {
        None
    }
}

#[test]
fn a_list_cut_short_makes_no_page_gone() {
    // The second look lists the rest.
    let r = check(&Short { cap: 2 }, &[1, 2, 3, 4]);
    assert_eq!((r.end.requests, r.end.done, r.end.failed), (3, 4, 0));
    assert!(r.pages.values().all(|p| p.page.is_some()));
    // It is cut short too: what it does not list is asked another time.
    let r = check(&Short { cap: 1 }, &[1, 2, 3, 4]);
    assert_eq!((r.end.requests, r.pages.keys().copied().collect::<Vec<_>>()), (3, vec![1, 2]));
    assert_eq!(
        r.failed,
        [(3, "ответ неполный".to_string()), (4, "ответ неполный".to_string())].into()
    );
}

#[test]
fn answers_keep_their_shape_on_disk() {
    let a = PageAnswer {
        page: Some(PageInfo { name: "P".into(), status: Some("published".into()), adult: true }),
        files: vec![PageFile {
            file_id: 7,
            name: "F".into(),
            version: None,
            kind: FileKind::Archived,
            date: Some(1_700_000_000),
            uri: "f-1-0-1700000000.7z".into(),
            sqid: Some("abc".into()),
            bytes: Some(12),
        }],
    };
    let v = serde_json::to_value(&a).unwrap();
    assert_eq!(
        v,
        json!({"page": {"name": "P", "status": "published", "adult": true}, "files": [{"fileId": 7, "name": "F", "version": null, "kind": "archived", "date": 1_700_000_000, "uri": "f-1-0-1700000000.7z", "sqid": "abc", "bytes": 12}]})
    );
    assert_eq!(serde_json::from_value::<PageAnswer>(v).unwrap(), a);
    assert_eq!(a.files[0].archive_name(), Some("f-1-0-1700000000.7z"));
}

#[test]
fn a_storage_path_is_no_archive_name_and_stays_as_it_came() {
    // Newer uploads: `uri` is where Nexus stores the file. It is kept as it is.
    let path = "c4/5f/44/c45f44dc-f4c2-40ec-ae90-636e67bdb130";
    let c = canned(json!({
        "p": {"totalCount": 1, "nodes": [{"modId": 1, "name": "P", "status": "published", "adultContent": false}]},
        "f1": [
            {"fileId": 11, "name": "New", "categoryId": 1, "uri": path},
            {"fileId": 12, "name": "Old", "categoryId": 4, "uri": " Old-1-1-0-1700000000.7z "},
            {"fileId": 13, "name": "None", "categoryId": 4, "uri": ""},
            {"fileId": 14, "name": "Back", "categoryId": 4, "uri": r"x\y.7z"},
        ],
    }));
    let f = &check(&c, &[1]).pages[&1].files;
    assert_eq!(f[0].uri, path);
    let names: Vec<Option<&str>> = f.iter().map(PageFile::archive_name).collect();
    assert_eq!(names, [None, Some("Old-1-1-0-1700000000.7z"), None, None]);
}
