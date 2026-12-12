//! The pair-patch click against the loopback mock (`crate::mock`) and a canned fake source: no
//! real network, no real key. Invented pages: a menu framework «Prisma Menus» with a patch, an
//! add-on, a mod that needs only it and a patch already in the build; 100 / 200 / 2 529 plain
//! requirers; a framework of 6 120; requirers and requirements of another game.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde_json::{Value, json};

use super::*;
use crate::ApiKey;
use crate::NexusError;
use crate::client::{ClientConfig, GraphQlAnswer, NexusClient, RateLimits};
use crate::mock::{MockConfig, MockPage, MockServer};
use crate::translations::gql::{COMPLEXITY_TARGET, estimate_text};
use crate::translations::{RUN_REQUESTS, unknown_note};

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

fn en(s: &MockServer, id: i64, name: &str) {
    s.add_page(MockPage::english(id, name, "1.0"));
}

/// «Prisma Menus» 1000 and its requirers; the build has 1001, 1002 and the patch 1003.
fn prisma(cfg: MockConfig) -> MockServer {
    let s = MockServer::start(cfg);
    en(&s, 1000, "Prisma Menus");
    en(&s, 1001, "Lantern Cinematics");
    en(&s, 1002, "Sky Widgets");
    en(&s, 2090, "Prisma Widgets Core");
    en(&s, 2001, "Prisma Menus - Lantern Cinematics Patch");
    s.set_requirements(
        2001,
        &[(1000, "Prisma Menus", ""), (1001, "Lantern Cinematics", "")],
    );
    en(&s, 2002, "Prisma Widgets for Sky Widgets");
    s.set_requirements(
        2002,
        &[
            (1000, "Prisma Menus", ""),
            (1002, "Sky Widgets", ""),
            (2090, "Prisma Widgets Core", ""),
        ],
    );
    en(&s, 2003, "Prisma Menus Addon");
    s.set_requirements(2003, &[(1000, "Prisma Menus", "")]);
    en(&s, 1003, "Prisma Menus - Installed Patch");
    s.set_requirements(
        1003,
        &[(1000, "Prisma Menus", ""), (1001, "Lantern Cinematics", "")],
    );
    s
}

fn build_ids() -> HashSet<i64> {
    [1001, 1002, 1003].into_iter().collect()
}

/// `n` plain requirers of `a` (ids from `first`).
fn plain(s: &MockServer, a: i64, first: i64, n: i64) {
    en(s, a, "Base Framework");
    for i in 0..n {
        let id = first + i;
        en(s, id, &format!("Plain Addition {i}"));
        s.set_requirements(id, &[(a, "Base Framework", "")]);
    }
}

/// `n` plain requirers of `a` that require `partner` too.
fn plain_with(s: &MockServer, a: i64, first: i64, n: i64, partner: i64) {
    en(s, a, "Base Framework");
    for i in 0..n {
        let id = first + i;
        en(s, id, &format!("Plain Addition {i}"));
        s.set_requirements(id, &[(a, "Base Framework", ""), (partner, "Partner", "")]);
    }
}

/// 200 requirers of 3000 that require «Address Library» 3001 too; 350 more mods require it (550
/// in all: a common dependency); requirer 40 007 names it.
fn common_world() -> MockServer {
    let s = MockServer::start(MockConfig::default());
    plain_with(&s, 3000, 40_000, 200, 3001);
    en(&s, 3001, "Address Library for SKSE Plugins");
    for i in 0..350 {
        let id = 60_000 + i;
        en(&s, id, &format!("Other Plugin {i}"));
        s.set_requirements(id, &[(3001, "Address Library for SKSE Plugins", "")]);
    }
    en(&s, 40_007, "Plain Addition 7 - Address Library Patch");
    s
}

#[test]
fn alias_costs_and_the_framework_threshold() {
    let first = first_page(266).cost;
    let next = page(266, 80).cost;
    let full = check(0, &[1; CHECK_IDS]).cost;
    let eighty = check(0, &[1; 80]).cost;
    let one = check(0, &[1]).cost;
    let counts = count(0, &[1; COUNT_IDS]).cost;
    println!(
        "costs: first page {first}, later page {next} ({} per request), check of {CHECK_IDS} {full} \
         ({} per request), check of 80 {eighty}, check of 1 {one}, counts of {COUNT_IDS} {counts} \
         ({} per request)",
        gql::per_request(next),
        gql::per_request(full),
        gql::per_request(counts)
    );
    assert_eq!((first, next, full, eighty, one), (404, 402, 3969, 5040, 63));
    assert_eq!((counts, gql::per_request(counts)), (640, 12));
    assert_eq!(gql::per_request(next), 19);
    assert_eq!(gql::per_request(full), 2, "two aliases of 63 per request");
    assert!(2 * full <= COMPLEXITY_TARGET);
    assert!(2 * check(0, &[1; CHECK_IDS + 1]).cost > COMPLEXITY_TARGET);
    assert_eq!(gql::per_request(eighty), 1);
    // (requirers, build ids) → requests.
    let plan: Vec<(u32, usize, u32)> = [
        (0, 0),
        (1, 0),
        (80, 0),
        (80, 1),
        (80, 2227),
        (81, 1),
        (126, 1),
        (127, 1),
        (200, 1),
        (2529, 1),
        (2529, 2227),
        (4410, 1),
        (4411, 1),
        (4536, 0),
        (4537, 0),
        (6120, 1),
    ]
    .iter()
    .map(|&(n, b)| (n, b, click_requests(n, b)))
    .collect();
    println!("requests per click: {plan:?}");
    assert_eq!(
        plan,
        [
            (0, 0, 1),
            (1, 0, 2),
            (80, 0, 2),
            (80, 1, 3),
            (80, 2227, 3),
            (81, 1, 4),
            (126, 1, 4),
            (127, 1, 5),
            (200, 1, 5),
            (2529, 1, 25),
            (2529, 2227, 27),
            (4410, 1, 40),
            (4411, 1, 41),
            (4536, 0, 40),
            (4537, 0, 41),
            (6120, 1, 55)
        ]
    );
    let thresholds: Vec<(usize, u32)> = [0, 1, 960, 961, 2227]
        .iter()
        .map(|&b| (b, framework_threshold(RUN_REQUESTS, b)))
        .collect();
    println!(
        "framework threshold at {RUN_REQUESTS} requests (build ids, requirers): {thresholds:?}"
    );
    assert_eq!(
        thresholds,
        [(0, 4536), (1, 4410), (960, 4410), (961, 4284), (2227, 4158)]
    );
    for (b, t) in thresholds {
        assert!(click_requests(t, b) <= RUN_REQUESTS && click_requests(t + 1, b) > RUN_REQUESTS);
    }
}

#[test]
fn up_to_80_requirers_take_three_requests_and_skip_the_build() {
    // Nothing requires a build mod: no counts, two requests.
    let s = prisma(MockConfig::default());
    let c = client(&s);
    let end = find(&c, 1000, &HashSet::new(), RUN_REQUESTS);
    assert_eq!(end.requests, 2);
    assert!(end.result.unwrap().requirement_counts.is_empty());
    // With the build: the requirer counts of its mods the candidates require.
    let s = prisma(MockConfig::default());
    let c = client(&s);
    let end = find(&c, 1000, &build_ids(), RUN_REQUESTS);
    assert_eq!(end.requests, 3);
    let q = s.graphql_queries();
    assert_eq!(q.len(), 3);
    for id in [1001, 1002] {
        assert!(q[2].contains(&gql::uid(id).to_string()), "{}", q[2]);
    }
    for id in [1000, 1003, 2090] {
        assert!(!q[2].contains(&gql::uid(id).to_string()), "{}", q[2]);
    }
    assert!(
        q[0].contains("modsRequiringThisMod(count: 80, offset: 0)"),
        "{}",
        q[0]
    );
    assert!(
        !q[1].contains(&gql::uid(1003).to_string()),
        "a requirer in the build is not checked: {}",
        q[1]
    );
    assert!(
        q.iter()
            .all(|x| estimate_text(x).is_some_and(|c| c <= COMPLEXITY_TARGET))
    );
    let raw = end.result.unwrap();
    assert_eq!(raw.title, "Prisma Menus");
    assert!(!raw.framework);
    let counts: Vec<(i64, u32, &str)> = raw
        .requirement_counts
        .iter()
        .map(|(id, c)| (*id, c.requirers, c.name.as_str()))
        .collect();
    assert_eq!(
        counts,
        [(1001, 2, "Lantern Cinematics"), (1002, 1, "Sky Widgets")]
    );
    assert_eq!((raw.requirers_total, raw.requirers_read), (4, 4));
    let mut req = raw.requirers.clone();
    req.sort_unstable();
    assert_eq!(req, [1003, 2001, 2002, 2003]);
    let mut checked = raw.checked.clone();
    checked.sort_unstable();
    assert_eq!(checked, [2001, 2002, 2003]);
    let p = raw.pages.iter().find(|p| p.mod_id == 2002).unwrap();
    assert_eq!(p.name, "Prisma Widgets for Sky Widgets");
    assert_eq!((p.requirements_total, p.requirements_read), (3, 3));
    assert_eq!(
        p.requirements[2],
        Requirement {
            mod_id: 2090,
            name: "Prisma Widgets Core".into(),
            game_id: Some(GAME_ID),
        }
    );
    assert_eq!(p.author, "Mock Author");
    assert_eq!(p.downloads, Some(5000));
    assert_eq!(p.updated_at.as_deref(), Some("2026-01-01T00:00:00.000Z"));
    // The classification of the answer.
    let mut build = Build::default();
    build
        .mods
        .insert(1001, vec![("Lantern Cinematics".into(), true)]);
    build
        .mods
        .insert(1002, vec![("Sky Widgets 6.11".into(), false)]);
    build
        .mods
        .insert(1003, vec![("Prisma Installed Patch".into(), true)]);
    let r = classify(
        &raw,
        &build,
        "2026-11-23T00:00:00.000Z",
        end.requests,
        false,
    );
    assert_eq!(r.state, PairPatchState::Found);
    let ids: Vec<i64> = r.candidates.iter().map(|c| c.nexus_mod_id).collect();
    assert_eq!(ids, [2001, 2002]);
    assert_eq!(r.installed[0].name, "Prisma Installed Patch");
    assert_eq!(
        r.candidates[1].why,
        [
            "требует ваш мод «Sky Widgets 6.11» (выключен)",
            "в названии нет слов «patch» / «патч» — может быть дополнением",
            "нужен ещё мод «Prisma Widgets Core» — его нет в сборке"
        ]
    );
}

#[test]
fn two_hundred_requirers_are_paged_checked_and_counted_in_five_requests() {
    let s = common_world();
    let c = client(&s);
    let installed: HashSet<i64> = [3001].into_iter().collect();
    let end = find(&c, 3000, &installed, RUN_REQUESTS);
    let raw = end.result.unwrap();
    assert_eq!(
        end.requests, 5,
        "first page, two later pages in one, 200 checks in two, the counts"
    );
    assert_eq!(end.requests, click_requests(200, installed.len()));
    let q = s.graphql_queries();
    assert_eq!(q.len(), 5);
    assert!(q[4].contains(&gql::uid(3001).to_string()), "{}", q[4]);
    assert_eq!(
        raw.requirement_counts[&3001],
        RequirementCount {
            requirers: 550,
            name: "Address Library for SKSE Plugins".into()
        }
    );
    // A common dependency: only the requirer that names it is a candidate.
    let mut b = Build::default();
    b.mods.insert(3001, vec![("Address Library".into(), true)]);
    let r = classify(&raw, &b, "t", end.requests, false);
    let ids: Vec<i64> = r.candidates.iter().map(|c| c.nexus_mod_id).collect();
    assert_eq!(ids, [40_007]);
    assert_eq!(
        r.candidates[0].why,
        [
            "требует ваш мод «Address Library» (упомянут в названии)",
            "в названии: patch"
        ]
    );
    assert!(
        q[1].contains("offset: 80") && q[1].contains("offset: 160"),
        "{}",
        q[1]
    );
    assert_eq!((raw.requirers_total, raw.requirers_read), (200, 200));
    assert_eq!(raw.requirers.len(), 200);
    assert_eq!(raw.pages.len(), 200);
    assert!(
        q.iter()
            .all(|x| estimate_text(x).is_some_and(|c| c <= COMPLEXITY_TARGET))
    );
    // Half of them in the build: one check request less.
    let s = common_world();
    let c = client(&s);
    let half: HashSet<i64> = (40_000..40_100).chain([3001]).collect();
    let end = find(&c, 3000, &half, RUN_REQUESTS);
    assert_eq!(end.requests, 4);
    assert_eq!(end.result.unwrap().pages.len(), 100);
}

#[test]
fn a_ussep_size_mod_reads_2529_requirers_in_25_requests() {
    // Every requirer also requires a build mod that 2 529 mods require: a common dependency.
    let s = MockServer::start(MockConfig::default());
    plain_with(&s, 266, 100_000, 2529, 267);
    en(&s, 267, "Base Partner");
    let c = client(&s);
    let installed: HashSet<i64> = [267].into_iter().collect();
    let end = find(&c, 266, &installed, RUN_REQUESTS);
    println!("2 529 requirers: {} requests", end.requests);
    assert_eq!(end.requests, 25);
    assert_eq!(end.requests, click_requests(2529, installed.len()));
    let raw = end.result.unwrap();
    assert_eq!(raw.requirement_counts[&267].requirers, 2529);
    let mut b = Build::default();
    b.mods.insert(267, vec![("Base Partner".into(), true)]);
    let r = classify(&raw, &b, "t", end.requests, false);
    assert_eq!(r.state, PairPatchState::None, "nothing names it");
    assert_eq!(
        (raw.requirers_read, raw.requirers.len(), raw.pages.len()),
        (2529, 2529, 2529)
    );
    assert!(
        s.graphql_queries()
            .iter()
            .all(|x| estimate_text(x).is_some_and(|c| c <= COMPLEXITY_TARGET))
    );
}

#[test]
fn an_unknown_id_a_429_low_limits_a_wrong_key_and_a_failed_alias_are_errors() {
    // Unknown: Nexus has no page.
    let s = prisma(MockConfig::default());
    let c = client(&s);
    let end = find(&c, 999_999, &HashSet::new(), RUN_REQUESTS);
    assert_eq!((end.requests, end.result), (1, Err(PairStop::Unknown)));
    assert!(unknown_note(999_999).starts_with("Nexus не знает мод 999999"));
    // A 429 after the first answer: an error, no partial answer.
    let s = MockServer::start(MockConfig {
        graphql_429_after: Some(1),
        retry_after: Some(120),
        ..MockConfig::default()
    });
    plain(&s, 3000, 40_000, 200);
    let c = client(&s);
    let end = find(&c, 3000, &HashSet::new(), RUN_REQUESTS);
    assert_eq!(end.requests, 2);
    assert_eq!(end.result, Err(PairStop::Stop(Stop::RateLimit(Some(120)))));
    // The pause after it: nothing leaves.
    let again = find(&c, 3000, &HashSet::new(), RUN_REQUESTS);
    assert_eq!(again.requests, 0);
    assert!(matches!(
        again.result,
        Err(PairStop::Stop(Stop::RateLimit(Some(_))))
    ));
    assert_eq!(s.graphql_queries().len(), 2);
    // Low rate limits: the first answer says so, the second request never leaves.
    let s = prisma(MockConfig {
        daily_remaining: 60,
        hourly_remaining: 10,
        ..MockConfig::default()
    });
    let c = client(&s);
    let end = find(&c, 1000, &build_ids(), RUN_REQUESTS);
    assert_eq!(end.requests, 1);
    assert!(
        matches!(end.result, Err(PairStop::Stop(Stop::LowRate(_)))),
        "{end:?}"
    );
    // A refused key.
    let s = prisma(MockConfig::default());
    let wrong = NexusClient::new(
        ClientConfig {
            api_base: s.api_base.clone(),
            app_version: "t".into(),
        },
        ApiKey::parse("wrong-key-0002").unwrap(),
    );
    let end = find(&wrong, 1000, &build_ids(), RUN_REQUESTS);
    assert_eq!(
        end.result,
        Err(PairStop::Stop(Stop::Error(NexusError::InvalidKey)))
    );
    // A failed forward-check alias: the whole click fails.
    let s = prisma(MockConfig {
        fail_aliases: vec!["c0".into()],
        ..MockConfig::default()
    });
    let c = client(&s);
    let end = find(&c, 1000, &build_ids(), RUN_REQUESTS);
    assert_eq!(end.requests, 2);
    assert_eq!(
        end.result,
        Err(PairStop::Failed(
            "Nexus не ответил по моду 1000: страницы зависимых модов: Internal server error".into()
        ))
    );
    // A failed requirer-count alias: the whole click fails too.
    let s = prisma(MockConfig {
        fail_aliases: vec!["n0".into()],
        ..MockConfig::default()
    });
    let c = client(&s);
    let end = find(&c, 1000, &build_ids(), RUN_REQUESTS);
    assert_eq!(end.requests, 3);
    assert_eq!(
        end.result,
        Err(PairStop::Failed(
            "Nexus не ответил по моду 1000: число зависимых у модов сборки: Internal server error"
                .into()
        ))
    );
    // A failed later page.
    let s = MockServer::start(MockConfig {
        fail_aliases: vec!["p80".into()],
        ..MockConfig::default()
    });
    plain(&s, 3000, 40_000, 100);
    let c = client(&s);
    let end = find(&c, 3000, &HashSet::new(), RUN_REQUESTS);
    assert!(
        matches!(&end.result, Err(PairStop::Failed(m)) if m.contains("зависимые моды")),
        "{end:?}"
    );
}

#[test]
fn a_query_refused_as_too_complex_is_split() {
    let s = MockServer::start(MockConfig {
        max_complexity: 4_500,
        ..MockConfig::default()
    });
    plain(&s, 3000, 40_000, 100);
    let c = client(&s);
    let end = find(&c, 3000, &HashSet::new(), RUN_REQUESTS);
    // First page, the second page, the checks (63 + 37 = 6 300) refused, then one per alias.
    assert_eq!(end.requests, 5);
    let raw = end.result.unwrap();
    assert_eq!(raw.pages.len(), 100);
    let refused = s
        .graphql_queries()
        .iter()
        .filter(|q| estimate_text(q).is_some_and(|c| c > 4_500))
        .count();
    assert_eq!(refused, 1);
}

#[test]
fn the_budget_decides_a_framework_after_the_first_answer() {
    let s = MockServer::start(MockConfig::default());
    plain(&s, 3000, 40_000, 200);
    let c = client(&s);
    // 200 requirers need 4 requests: with 3 the mod is a framework for this click.
    let end = find(&c, 3000, &HashSet::new(), 3);
    assert_eq!(end.requests, 1);
    let raw = end.result.unwrap();
    assert!(raw.framework);
    assert_eq!((raw.requirers_total, raw.requirers_read), (200, 0));
    assert!(raw.requirers.is_empty() && raw.pages.is_empty() && raw.checked.is_empty());
}

// ------------------------------------------------------------------------------ canned source

/// A fake source: request 1 answers `first` as `a`; forward checks and counts answer the pages
/// of the uids asked from `pages`; `errors` (alias, message) are sent along with the data of
/// their alias (a nested error); every query is kept.
struct Canned {
    first: Value,
    pages: HashMap<i64, Value>,
    errors: Vec<(String, String)>,
    sent: Mutex<Vec<String>>,
}

fn uids(f: &gql::Field) -> Vec<i64> {
    f.args["filter"]["filter"][0]["id"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v["value"].as_str()?.parse::<i64>().ok())
                .filter_map(gql::mod_of_uid)
                .collect()
        })
        .unwrap_or_default()
}

impl GraphQlSource for Canned {
    fn graphql(&self, query: &str, what: &str) -> crate::Result<GraphQlAnswer> {
        assert_eq!(what, "поиск патчей");
        self.sent.lock().unwrap().push(query.to_string());
        let mut data = serde_json::Map::new();
        for f in gql::parse(query).unwrap() {
            let v = if f.key() == "a" {
                self.first.clone()
            } else {
                let nodes: Vec<Value> = uids(&f)
                    .iter()
                    .filter_map(|id| self.pages.get(id).cloned())
                    .collect();
                json!({ "nodes": nodes })
            };
            data.insert(f.key().to_string(), v);
        }
        let errors = self
            .errors
            .iter()
            .filter(|(alias, _)| data.contains_key(alias))
            .map(|(alias, message)| crate::client::GraphQlError {
                message: message.clone(),
                code: None,
                alias: Some(alias.clone()),
            })
            .collect();
        Ok(GraphQlAnswer {
            data: Value::Object(data),
            errors,
        })
    }
    fn rate_limits(&self) -> RateLimits {
        RateLimits::default()
    }
    fn paused_for(&self, _: i64) -> Option<u64> {
        None
    }
}

#[test]
fn a_framework_reads_one_page_and_stops() {
    let nodes: Vec<Value> = (0..80)
        .map(|i| json!({"modId": 7000 + i, "gameId": 1704}))
        .collect();
    let src = Canned {
        first: json!({"name": "Unofficial Skyrim Special Edition Patch",
            "modRequirements": {"modsRequiringThisMod": {"totalCount": 6120, "nodes": nodes}}}),
        pages: HashMap::new(),
        errors: Vec::new(),
        sent: Mutex::new(Vec::new()),
    };
    let end = find(&src, 266, &HashSet::new(), RUN_REQUESTS);
    assert_eq!(end.requests, 1);
    let raw = end.result.unwrap();
    assert!(raw.framework);
    assert_eq!((raw.requirers_total, raw.requirers_read), (6120, 0));
    let r = classify(&raw, &Build::default(), "t", 1, false);
    assert_eq!(r.state, PairPatchState::Framework);
    assert_eq!(r.requirers_read, 0);
    assert_eq!(
        r.note.as_deref(),
        Some(
            "От этого мода зависят 6\u{A0}120 модов на Nexus — за одно нажатие их не прочитать. Ищите \
             патч с кнопки у второго мода: его зависимые моды тоже проверяются на этот."
        )
    );
}

#[test]
fn requirers_and_requirements_of_another_game_are_left_out() {
    // Ids as strings and numbers; a requirer of another game (110) and A itself among them.
    let src = Canned {
        first: json!({"name": "Prisma Menus", "modRequirements": {"modsRequiringThisMod": {"totalCount": 4, "nodes": [
            {"modId": "2001", "gameId": "1704"},
            {"modId": 2005, "gameId": 110},
            {"modId": 1000, "gameId": 1704},
            {"modId": 2006}
        ]}}}),
        pages: [
            (2001, json!({"modId": "2001", "name": "Prisma Menus &amp; Sky Widgets", "version": "1.2", "author": "A",
                "adultContent": true, "updatedAt": 1_763_000_000, "downloads": "77",
                "modRequirements": {"nexusRequirements": {"totalCount": 12, "nodes": [
                    {"modId": "1000", "modName": "Prisma Menus", "gameId": "1704"},
                    {"modId": "1002", "modName": "Sky Widgets", "gameId": "1704"},
                    {"modId": "77", "modName": "Fallout Thing", "gameId": "1151"},
                    {"modId": null, "modName": "LoversLab page", "gameId": null}
                ]}}})),
            (2006, json!({"modId": 2006, "name": "No Requirements Listed",
                "modRequirements": {"nexusRequirements": {"totalCount": 0, "nodes": []}}})),
        ]
        .into_iter()
        .collect(),
        errors: Vec::new(),
        sent: Mutex::new(Vec::new()),
    };
    let installed: HashSet<i64> = [1002, 77].into_iter().collect();
    let end = find(&src, 1000, &installed, RUN_REQUESTS);
    assert_eq!(end.requests, 3);
    let raw = end.result.unwrap();
    assert_eq!(
        raw.requirers,
        [2001, 2006],
        "another game's requirer and A itself left out"
    );
    assert_eq!(raw.requirers_read, 4);
    let sent = src.sent.lock().unwrap().clone();
    assert!(!sent[1].contains(&gql::uid(2005).to_string()));
    // Counts for the build mod of this game only (Nexus did not return it: 0).
    assert!(
        sent[2].contains(&gql::uid(1002).to_string())
            && !sent[2].contains(&gql::uid(77).to_string())
    );
    assert_eq!(
        raw.requirement_counts.keys().copied().collect::<Vec<_>>(),
        [1002]
    );
    assert_eq!(raw.requirement_counts[&1002].requirers, 0);
    let p = &raw.pages[0];
    assert_eq!(p.name, "Prisma Menus & Sky Widgets");
    assert!(p.adult);
    assert_eq!(p.downloads, Some(77));
    assert_eq!(p.updated_at.as_deref(), Some("2025-11-13T02:13:20.000Z"));
    assert_eq!((p.requirements_total, p.requirements_read), (12, 4));
    assert_eq!(p.requirements.len(), 3, "the external one has no id");
    assert_eq!(p.requirements[2].game_id, Some(1151));
    let mut build = Build::default();
    build.mods.insert(1002, vec![("Sky Widgets".into(), true)]);
    build
        .mods
        .insert(77, vec![("Same Id Other Game".into(), true)]);
    let r = classify(&raw, &build, "t", 2, false);
    let c = &r.candidates[0];
    assert_eq!(
        c.partners.len(),
        1,
        "a requirement of another game is no partner"
    );
    assert!(c.missing.is_empty(), "nor missing");
    assert_eq!(c.requirements_unread, 8);
    assert!(c.adult);
}

/// A canned world of A 1000 with one requirer 2001 that requires the build mod 1002.
fn canned(first: Value, page: Value, count: Value, errors: &[(&str, &str)]) -> Canned {
    Canned {
        first,
        pages: [(2001, page), (1002, count)].into_iter().collect(),
        errors: errors
            .iter()
            .map(|(a, m)| (a.to_string(), m.to_string()))
            .collect(),
        sent: Mutex::new(Vec::new()),
    }
}

fn first_ok() -> Value {
    json!({"name": "Prisma Menus", "modRequirements": {"modsRequiringThisMod": {"totalCount": 1,
        "nodes": [{"modId": 2001, "gameId": 1704}]}}})
}

fn page_ok() -> Value {
    json!({"modId": 2001, "name": "Prisma Menus - Sky Widgets Patch", "modRequirements": {"nexusRequirements":
        {"totalCount": 2, "nodes": [{"modId": 1000, "modName": "Prisma Menus", "gameId": 1704},
                                    {"modId": 1002, "modName": "Sky Widgets", "gameId": 1704}]}}})
}

fn count_ok() -> Value {
    json!({"modId": 1002, "name": "Sky Widgets", "modRequirements": {"modsRequiringThisMod": {"totalCount": 40000}}})
}

#[test]
fn nested_errors_and_missing_lists_or_totals_fail_the_click() {
    let build: HashSet<i64> = [1002].into_iter().collect();
    let go = |c: &Canned| find(c, 1000, &build, RUN_REQUESTS);
    let failed = |what: &str, e: &str| {
        Err(PairStop::Failed(format!(
            "Nexus не ответил по моду 1000: {what}: {e}"
        )))
    };
    // The whole answer as it should be: three requests, Address Library-like count read.
    let ok = go(&canned(first_ok(), page_ok(), count_ok(), &[]));
    assert_eq!(ok.requests, 3);
    assert_eq!(
        ok.result.unwrap().requirement_counts[&1002].requirers,
        40_000
    );
    // A nested error on the first page (its requirer list null): not «none».
    let first_null =
        json!({"name": "Prisma Menus", "modRequirements": {"modsRequiringThisMod": null}});
    let end = go(&canned(
        first_null.clone(),
        page_ok(),
        count_ok(),
        &[("a", "Internal error")],
    ));
    assert_eq!(
        (end.requests, end.result),
        (1, failed("страница мода", "Internal error"))
    );
    // The same without an error, or with the list but no total: not trusted either.
    let end = go(&canned(first_null, page_ok(), count_ok(), &[]));
    assert_eq!(end.result, failed("зависимые моды", "ответ неполный"));
    let no_total = json!({"name": "Prisma Menus", "modRequirements": {"modsRequiringThisMod":
        {"nodes": [{"modId": 2001, "gameId": 1704}]}}});
    let end = go(&canned(no_total, page_ok(), count_ok(), &[]));
    assert_eq!(
        (end.requests, end.result),
        (1, failed("зависимые моды", "ответ неполный"))
    );
    // A nested error in a forward check (the candidate's requirements null).
    let page_null =
        json!({"modId": 2001, "name": "Prisma Menus - Sky Widgets Patch", "modRequirements": null});
    let end = go(&canned(
        first_ok(),
        page_null.clone(),
        count_ok(),
        &[("c0", "Internal error")],
    ));
    assert_eq!(
        (end.requests, end.result),
        (2, failed("страницы зависимых модов", "Internal error"))
    );
    let end = go(&canned(first_ok(), page_null, count_ok(), &[]));
    assert_eq!(
        end.result,
        failed(
            "страницы зависимых модов",
            "требования мода 2001: ответ неполный"
        )
    );
    // A nested error in a count (the total null): Address Library would pass as a regular partner.
    let count_null = json!({"modId": 1002, "name": "Sky Widgets", "modRequirements": {"modsRequiringThisMod": null}});
    let end = go(&canned(
        first_ok(),
        page_ok(),
        count_null.clone(),
        &[("n0", "Internal error")],
    ));
    assert_eq!(
        (end.requests, end.result),
        (
            3,
            failed("число зависимых у модов сборки", "Internal error")
        )
    );
    let end = go(&canned(first_ok(), page_ok(), count_null, &[]));
    assert_eq!(
        end.result,
        failed("число зависимых у модов сборки", "мод 1002: ответ неполный")
    );
    // A build mod Nexus does not return at all keeps 0 (not common), as before.
    let mut gone = canned(first_ok(), page_ok(), Value::Null, &[]);
    gone.pages.remove(&1002);
    let raw = go(&gone).result.unwrap();
    assert_eq!(raw.requirement_counts[&1002].requirers, 0);
}
