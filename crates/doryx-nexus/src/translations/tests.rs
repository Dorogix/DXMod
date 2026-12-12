//! Unit tests of the translation search (no network): query builders and the cost model,
//! answers shaped like the real ones (`docs\notes\ru-radar-nexus.md`), name keys, the
//! classification on invented names shaped like the research's cases, versions, order.

use serde_json::json;

use super::answer;
use super::gql::{self, COMPLEXITY_TARGET, estimate_text, parse};
use super::names::{
    self, Confidence, HitFacts, OriginalNames, VersionMatch, classify, name_keys, version_match,
};
use super::*;

// ------------------------------------------------------------------------------ queries

#[test]
fn uids_are_game_id_shifted_or_mod_id() {
    assert_eq!(gql::uid(129696), 7318624402080);
    assert_eq!(gql::mod_of_uid(7318624402080), Some(129696));
    assert_eq!(gql::mod_of_uid(42), None);
}

#[test]
fn the_cost_model_reproduces_the_observed_figures() {
    // A `mods` node with one scalar field: 5.
    assert_eq!(
        estimate_text(
            r#"query { m: mods(filter: { gameId: [{value: "1704"}] }, count: 1) { nodes { modId } } }"#
        ),
        Some(5)
    );
    // A `modsRequiringThisMod` node with one field: 4 (plus the `mod` and `modRequirements` objects).
    assert_eq!(
        estimate_text(
            r#"{ p: mod(modId: "266", gameId: "1704") { modRequirements { modsRequiringThisMod(count: 1) { nodes { modId } } } } }"#
        ),
        Some(2 + 4)
    );
    // The note's query A per node: six fields and `nexusRequirements(count: 6)`: 30.
    let a = r#"query { n: mods(filter: { gameId: [{value: "1704"}] }, count: 1) { nodes { modId name version createdAt updatedAt adultContent
        modRequirements { nexusRequirements(count: 6) { totalCount nodes { modId } } } } } }"#;
    assert_eq!(estimate_text(a), Some(30));
    // 15 such aliases of 20 nodes (the note's «15 fit one request») stay under 10 000.
    const { assert!(15 * 20 * 30 < gql::COMPLEXITY_LIMIT) };
}

#[test]
fn originals_check_uses_or_lists_of_uids_with_the_game() {
    let q = gql::originals(&[266, 129696]);
    assert_eq!(
        q.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(),
        ["o", "ru"]
    );
    let or = r#"filter: [{ op: OR, id: [{value: "7318624272650"}, {value: "7318624402080"}] }]"#;
    assert_eq!(gql::uid(266), 7318624272650);
    for a in &q {
        assert!(a.text.contains(or), "{}", a.text);
        assert!(
            a.text.contains(r#"gameId: [{value: "1704"}]"#),
            "{}",
            a.text
        );
        assert!(a.text.contains("count: 2)"), "{}", a.text);
    }
    assert!(
        q[0].text
            .contains("modsRequiringThisMod(count: 1) { totalCount }")
    );
    assert!(q[1].text.contains(r#"languageName: [{value: "Russian"}]"#));
    assert!(
        q[1].text
            .contains("nexusRequirements(count: 6) { nodes { modId modName } }")
    );
    // 80 ids (the page limit) in one request, well under the target.
    let ids: Vec<i64> = (1..=80).collect();
    let full = gql::originals(&ids);
    let cost: u32 = full.iter().map(|a| a.cost).sum();
    assert!(full[0].text.contains("count: 80)"));
    assert!(cost < COMPLEXITY_TARGET, "{cost}");
    let text = gql::request("DxmodRuOriginals", &full);
    assert_eq!(estimate_text(&text), Some(cost));
    assert_eq!(gql::pack(full).len(), 1);
}

#[test]
fn name_search_ors_the_stemmed_keys_inside_a_nested_filter() {
    let keys = vec!["Unofficial Skyrim Patch".to_string(), "USSEP".to_string()];
    let a = gql::names(266, &keys);
    assert_eq!(a.key, "n266");
    assert!(a.text.starts_with("n266: mods(filter: { gameId: [{value: \"1704\"}], languageName: [{value: \"Russian\"}], "), "{}", a.text);
    assert!(a.text.contains(r#"filter: [{ op: OR, nameStemmed: [{value: "Unofficial Skyrim Patch", op: MATCHES}, {value: "USSEP", op: MATCHES}] }]"#), "{}", a.text);
    assert!(a.text.contains("count: 20)"));
    assert!(
        a.text
            .contains("nexusRequirements(count: 6) { totalCount nodes { modId notes } }")
    );
    // 20 × (4 + 8 fields + modRequirements 1 + nexusRequirements 6 × (2 + 2) + totalCount 1) + totalCount.
    assert_eq!(a.cost, 20 * 38 + 1);
    // Ten per request under the target; thirty make three requests.
    let many: Vec<_> = (0..30).map(|i| gql::names(i, &keys)).collect();
    let packs = gql::pack(many);
    assert_eq!(packs.iter().map(Vec::len).collect::<Vec<_>>(), [10, 10, 10]);
    for p in &packs {
        let t = gql::request("DxmodRuNames", p);
        assert!(estimate_text(&t).unwrap() <= COMPLEXITY_TARGET);
    }
    // Quotes and backslashes in a key survive the round trip.
    let odd = gql::names(1, &[r#"Nether's "Best" \ Mod"#.to_string()]);
    let f = parse(&format!("{{ {} }}", odd.text)).unwrap();
    let inner = &f[0].args["filter"]["filter"][0]["nameStemmed"][0]["value"];
    assert_eq!(inner, &json!(r#"Nether's "Best" \ Mod"#));
}

fn counts(f: &gql::Field, out: &mut Vec<i64>) {
    if let Some(c) = f.int_arg("count") {
        out.push(c);
    }
    for s in &f.selection {
        counts(s, out);
    }
}

#[test]
fn requirers_files_and_russian_filters_keep_game_id_next_to_mod_id() {
    let r = gql::requirers(266);
    assert_eq!(
        r.text,
        r#"r266: mod(modId: "266", gameId: "1704") { modRequirements { modsRequiringThisMod(count: 80, offset: 0) { totalCount nodes { modId } } } }"#
    );
    assert_eq!(r.cost, 2 + 80 * 4 + 1);
    assert_eq!(gql::per_request(r.cost), 24);
    let f = gql::files(134973);
    assert!(f.text.starts_with(r#"f134973: modFiles(modId: "134973", gameId: "1704") { fileId name version categoryId date"#));
    assert_eq!(f.cost, gql::FILES_ASSUMED * (4 + 8));
    let q = gql::russian_among(3, &[129696, 4517]);
    assert!(q.text.starts_with("q3: mods("));
    assert!(
        q.text.contains(r#"languageName: [{value: "Russian"}], filter: [{ op: OR, id: [{value: "7318624402080"}, {value: "7318624276901"}] }] }, count: 80)"#),
        "{}",
        q.text
    );
    assert!(2 * q.cost < COMPLEXITY_TARGET);
    // Every page asks for at most 80 nodes.
    let ids: Vec<i64> = (1..=200).collect();
    let all: Vec<gql::Alias> = [
        gql::names(1, &["X Y".into()]),
        r.clone(),
        q.clone(),
        f.clone(),
    ]
    .into_iter()
    .chain(gql::originals(&ids))
    .collect();
    for a in &all {
        let fields = parse(&format!("{{ {} }}", a.text)).unwrap();
        let mut cs = Vec::new();
        counts(&fields[0], &mut cs);
        assert!(cs.iter().all(|&c| c <= 80), "{cs:?} in {}", a.text);
    }
}

#[test]
fn the_parser_reads_variables_enums_lists_and_rejects_junk() {
    let f = parse("query DxmodModRequirements($modId: ID!, $gameId: ID!) { mod(modId: $modId, gameId: $gameId) { modId } }").unwrap();
    assert_eq!(f[0].args["modId"], json!("$modId"));
    let f = parse(r#"{ a: mods(filter: { adultContent: [{value: false}], filter: [{ op: OR, name: [{value: "x", op: WILDCARD}] }] }, count: 5, offset: -1) { totalCount } }"#).unwrap();
    assert_eq!(f[0].key(), "a");
    assert_eq!(
        f[0].args["filter"]["adultContent"][0]["value"],
        json!(false)
    );
    assert_eq!(f[0].args["filter"]["filter"][0]["op"], json!("OR"));
    assert_eq!(f[0].int_arg("offset"), Some(-1));
    assert!(parse("mutation { x }").is_err());
    assert!(parse("{ a(b: ) }").is_err());
    assert!(parse("{ a } }").is_err());
    assert!(parse(r#"{ a(b: "open) }"#).is_err());
}

// ------------------------------------------------------------------------------ answers

#[test]
fn answers_shaped_like_the_real_ones_are_read() {
    // Query A of the note, trimmed: modId as a number, requirement ids as strings, entities.
    let v = json!({"totalCount": 16, "nodes": [
        {"modId": 129696, "name": "Unofficial Skyrim Special Edition Patch - USSEP - Russian - 4.3.8", "version": "4.3.8",
         "createdAt": "2024-09-20T13:40:54Z", "updatedAt": "2026-03-16T06:03:11Z", "adultContent": false, "author": "dem6nd", "downloads": 51234,
         "modRequirements": {"nexusRequirements": {"totalCount": 1, "nodes": [{"modId": "266", "notes": "[b]Требуется[/b] оригинал"}]}}},
        {"modId": "4517", "name": "Tom&#39;s mod RU", "version": "", "updatedAt": null, "adultContent": true,
         "modRequirements": {"nexusRequirements": {"totalCount": 0, "nodes": []}}},
        {"modId": null, "name": "broken"}
    ]});
    let (hits, total) = answer::hits(&v);
    assert_eq!(total, 16);
    assert_eq!(hits.len(), 2);
    assert_eq!(
        (
            hits[0].mod_id,
            hits[0].version.as_deref(),
            hits[0].downloads
        ),
        (129696, Some("4.3.8"), Some(51234))
    );
    assert_eq!(
        hits[0].updated_at.as_deref(),
        Some("2026-03-16T06:03:11.000Z")
    );
    assert_eq!(
        hits[0].requirements,
        [(266, "Требуется оригинал".to_string())]
    );
    assert_eq!(hits[0].requirements_total, 1);
    assert_eq!(
        (
            hits[1].name.as_str(),
            hits[1].version.as_deref(),
            hits[1].adult,
            hits[1].updated_at.as_deref()
        ),
        ("Tom's mod RU", None, true, None)
    );
    // The originals check.
    let o = json!({"nodes": [{"modId": 266, "name": "Unofficial Skyrim Special Edition Patch - USSEP", "version": "4.3.9c", "author": "Arthmoor",
        "adultContent": false, "updatedAt": "2026-09-05T10:00:00Z", "modRequirements": {"modsRequiringThisMod": {"totalCount": 2529}}}]});
    let info = answer::originals(&o);
    assert_eq!(
        (
            info[0].mod_id,
            info[0].requirers,
            info[0].version.as_deref()
        ),
        (266, Some(2529), Some("4.3.9c"))
    );
    let ru = json!({"nodes": [{"modId": 114284, "modRequirements": {"nexusRequirements": {"nodes": [{"modId": "41286", "modName": "Survival Mode"}]}}},
        {"modId": 77, "modRequirements": {"nexusRequirements": {"nodes": []}}}]});
    let selves = answer::russian_selves(&ru);
    assert_eq!(
        selves[0].requirements,
        [(41286, "Survival Mode".to_string())]
    );
    assert!(selves[1].requirements.is_empty());
    // Requirers of a mod.
    let p = json!({"modRequirements": {"modsRequiringThisMod": {"totalCount": 3, "nodes": [{"modId": 5}, {"modId": "6"}]}}});
    assert_eq!(answer::requirers(&p), (vec![5, 6], 3));
}

#[test]
fn files_drop_removed_ones_read_both_date_forms_and_shorten_descriptions() {
    let long = format!("[center]{}[/center]", "Только .txt / .txt Only ".repeat(20));
    let v = json!([
        {"fileId": 703513, "name": "TrueHUD - MCM RU", "version": "1.1.10", "categoryId": 1, "date": 1767087159, "size": 6, "sizeInBytes": "6096",
         "description": "Только .txt / .txt Only          Требуется оригинал"},
        {"fileId": 703000, "name": "Old", "version": "1.1.9", "categoryId": 4, "date": "2025-06-01T00:00:00Z", "size": 5, "sizeInBytes": null, "description": long},
        {"fileId": 703001, "name": "Gone", "version": "1.0", "categoryId": 6, "date": 1, "description": ""},
        {"fileId": 703002, "name": "Extra", "version": "1.1.10", "categoryId": 3, "date": "1767087000", "description": "<br />x"},
        {"fileId": 703003, "name": "Newer main", "version": "1.2", "categoryId": 1, "date": 1767090000, "description": ""}
    ]);
    let f = answer::files(&v);
    assert_eq!(
        f.iter().map(|x| x.file_id).collect::<Vec<_>>(),
        [703003, 703513, 703002, 703000],
        "main newest first, removed gone"
    );
    let main = &f[1];
    assert_eq!(
        (main.category, main.size_bytes, main.uploaded_at.as_deref()),
        (
            FileCategory::Main,
            Some(6096),
            Some("2025-12-30T09:32:39.000Z")
        )
    );
    assert_eq!(
        main.description,
        "Только .txt / .txt Only Требуется оригинал"
    );
    assert_eq!(f[2].category, FileCategory::Optional);
    assert_eq!(
        f[2].uploaded_at.as_deref(),
        Some("2025-12-30T09:30:00.000Z"),
        "seconds as a string"
    );
    assert_eq!(
        f[3].uploaded_at.as_deref(),
        Some("2025-06-01T00:00:00.000Z")
    );
    assert_eq!(
        (f[3].size_bytes, f[3].category),
        (Some(5 * 1024), FileCategory::Old)
    );
    assert!(
        f[3].description.chars().count() <= answer::DESCRIPTION_MAX
            && f[3].description.ends_with('…')
    );
    assert_eq!(answer::file_category(7), Some(FileCategory::Archived));
    assert_eq!(answer::file_category(5), Some(FileCategory::Misc));
    assert_eq!(answer::file_category(6), None);
}

// ------------------------------------------------------------------------------ names

#[test]
fn name_keys_take_the_main_part_acronyms_long_parts_and_the_folder() {
    assert_eq!(
        name_keys("Unofficial Skyrim Special Edition Patch - USSEP", None),
        ["Unofficial Skyrim Patch", "USSEP"]
    );
    assert_eq!(
        name_keys("USSEP - Unofficial Skyrim Special Edition Patch", None),
        ["USSEP", "Unofficial Skyrim Patch"]
    );
    assert_eq!(
        name_keys("TrueHUD - HUD Additions", Some("TrueHUD")),
        ["TrueHUD"]
    );
    assert_eq!(
        name_keys(
            "Arcanum Weave - A Magic Overhaul",
            Some("Arcanum Weave - A Magic Overhaul SE 2.5.0")
        ),
        ["Arcanum Weave"]
    );
    assert_eq!(
        name_keys("Serana Dialogue Add-On", None),
        ["Serana Dialogue Add On"]
    );
    assert_eq!(
        name_keys("Legacy of the Dragonborn", Some("LotD SE 6.11 [main]")),
        ["Legacy of the Dragonborn", "LotD"]
    );
    assert_eq!(name_keys("Precision 2.0.6", None), ["Precision"]);
    assert_eq!(name_keys("Lux - 7.1", None), ["Lux"]);
    // A more general folder key replaces a narrower name key.
    assert_eq!(
        name_keys("Romance Talk Overhaul Lite", Some("Romance Talk Overhaul")),
        ["Romance Talk Overhaul"]
    );
    // Generic words alone are no key; the whole name when nothing else is left.
    assert_eq!(name_keys("Patch", None), ["Patch"]);
    assert_eq!(name_keys("Weapon Pack (SE)", None), ["Weapon Pack"]);
    // At most four.
    let k = name_keys(
        "Grand Northern Roads - GNR - Cobbled Paths Edition: Western Valleys | NRX",
        Some("Northern Ways Collection"),
    );
    assert!(k.len() <= names::MAX_KEYS, "{k:?}");
    assert_eq!(&k[..2], ["Grand Northern Roads", "GNR"]);
}

#[test]
fn tokens_acronyms_and_stemmed_matching() {
    assert_eq!(
        names::tokens("Immersive Armors - Russian translation v8.1 SE"),
        ["immersive", "armor"]
    );
    assert_eq!(
        names::tokens("Herbalist - Food - Patches RU"),
        ["herbalist", "food", "patch"]
    );
    assert_eq!(
        names::tokens("Serene Dialogue Add-On RUS"),
        ["serene", "dialogue", "addon"]
    );
    assert_eq!(
        names::tokens("Патч совместимости для Frost"),
        ["patch", "compatibility", "frost"]
    );
    assert_eq!(
        names::acronyms("Unofficial Skyrim Special Edition Patch - USSEP (SKSE, MCM) III XP32"),
        ["USSEP", "XP32"]
    );
    assert!(names::stem_matches(
        "Unofficial Skyrim Patch",
        "Unofficial Skyrim Special Edition Patch - Russian"
    ));
    assert!(names::stem_matches(
        "Serene Dialogue Add On",
        "Serene Dialogue Add-On RU"
    ));
    assert!(!names::stem_matches(
        "Unofficial Skyrim Patch",
        "4.2.9a RUS - Unofficial SSE Patch"
    ));
    assert!(names::stem_matches(
        "Immersive Armor",
        "Immersive Armors RU"
    ));
}

fn orig(name: &str, framework: bool) -> OriginalNames {
    OriginalNames::new(1000, name, framework)
}

fn classify_one(
    o: &OriginalNames,
    name: &str,
    req: bool,
    only: bool,
    by_name: bool,
) -> Option<names::Verdict> {
    classify(
        o,
        &HitFacts {
            name,
            requires_original: req,
            requires_only_original: only,
            by_name,
        },
    )
}

#[test]
fn a_full_name_translation_is_a_translation() {
    let o = orig("Arcanum Weave - A Magic Overhaul", false);
    let v = classify_one(
        &o,
        "Arcanum Weave - A Magic Overhaul RU 2.5.0",
        false,
        false,
        true,
    )
    .unwrap();
    assert_eq!(v.confidence, Confidence::Translation);
    assert_eq!(v.why, ["название как у оригинала"]);
    let v = classify_one(
        &o,
        "Arcanum Weave - A Magic Overhaul - Русский перевод",
        true,
        true,
        true,
    )
    .unwrap();
    assert_eq!(v.confidence, Confidence::Translation);
    assert_eq!(v.why, ["название как у оригинала", "требует оригинал"]);
    // Unrelated names are dropped.
    assert_eq!(classify_one(&o, "Frost Armor RU", false, false, true), None);
}

#[test]
fn an_acronym_only_name_is_a_translation_an_acronym_with_another_mod_is_maybe() {
    let o = orig("Unofficial Frostfall Edition Patch - UFEP", true);
    let v = classify_one(&o, "UFEP RU 4.3.9c", false, false, true).unwrap();
    assert_eq!(v.confidence, Confidence::Translation);
    assert_eq!(v.why, ["название — сокращение оригинала («UFEP»)"]);
    let v = classify_one(&o, "Thornwood - UFEP Patch (Russian)", true, false, true).unwrap();
    assert_eq!(v.confidence, Confidence::Maybe);
    assert_eq!(v.why, ["в названии есть «UFEP»", "требует оригинал"]);
    // The full name without the acronym.
    let v = classify_one(
        &o,
        "Unofficial Frostfall Patch - русская версия",
        false,
        false,
        true,
    )
    .unwrap();
    assert_eq!(v.confidence, Confidence::Translation);
}

#[test]
fn a_long_extra_tail_needs_the_requirement() {
    let o = orig("Serene Dialogue Add-On", false);
    let short = classify_one(
        &o,
        "Serene Dialogue Add-On - Russian translation with fixed lines and voice",
        false,
        false,
        true,
    )
    .unwrap();
    // Words of its own («lines», «voice») and no requirement: another mod of the family.
    assert_eq!(short.confidence, Confidence::Maybe, "{short:?}");
    assert_eq!(short.why[0], "похоже на перевод соседнего мода");
    let short_req = classify_one(
        &o,
        "Serene Dialogue Add-On - Russian translation with fixed lines and voice",
        true,
        true,
        true,
    )
    .unwrap();
    assert_eq!(
        short_req.confidence,
        Confidence::Translation,
        "{short_req:?}"
    );
    let long = "Serene Dialogue Add-On - Russian translation with fixed lines, new voice acting and extra scenes";
    // Three other Latin words and no requirement: another mod, dropped.
    assert_eq!(classify_one(&o, long, false, false, true), None);
    let v = classify_one(&o, long, true, true, true).unwrap();
    assert_eq!(v.confidence, Confidence::Translation);
    assert_eq!(
        v.why,
        [
            "в названии есть название оригинала и другие слова",
            "требует оригинал"
        ]
    );
}

#[test]
fn a_patch_translation_that_requires_only_the_original_stays_maybe() {
    let o = orig("Herbalist - A Potion Overhaul", false);
    let v = classify_one(&o, "Herbalist - Food - Patches RU", true, true, true).unwrap();
    assert_eq!(v.confidence, Confidence::Maybe);
    assert_eq!(
        v.why,
        [
            "похоже на перевод патча",
            "название совпадает с основной частью названия оригинала",
            "требует оригинал"
        ]
    );
    let v = classify_one(
        &o,
        "Herbalist - Патч совместимости с Frost",
        true,
        false,
        true,
    )
    .unwrap();
    assert_eq!(
        (v.confidence, v.why[0].as_str()),
        (Confidence::Maybe, "похоже на перевод патча")
    );
    // The original's own «Patch» is no marker.
    let usp = orig("Unofficial Frostfall Edition Patch - UFEP", false);
    assert_eq!(
        classify_one(
            &usp,
            "Unofficial Frostfall Edition Patch RU",
            false,
            false,
            true
        )
        .unwrap()
        .confidence,
        Confidence::Translation
    );
}

#[test]
fn a_translation_of_a_sibling_mod_stays_maybe() {
    let o = orig("Romance Talk Overhaul Lite", false);
    let v = classify_one(
        &o,
        "Romance Talk Overhaul - RTO SE - Russian",
        false,
        false,
        true,
    )
    .unwrap();
    assert_eq!(v.confidence, Confidence::Maybe);
    assert_eq!(
        v.why,
        [
            "у оригинала в названии «Lite», у этого мода — нет",
            "название совпадает частично"
        ]
    );
    let o = orig("Romance Talk Overhaul", false);
    let v = classify_one(&o, "Romance Talk Overhaul Lite RU", false, false, true).unwrap();
    assert_eq!(
        (v.confidence, v.why[0].as_str()),
        (
            Confidence::Maybe,
            "в названии «Lite», которого нет у оригинала"
        )
    );
    assert_eq!(
        classify_one(
            &orig("Romance Talk Overhaul Lite", false),
            "Romance Talk Overhaul Lite RU",
            false,
            false,
            true
        )
        .unwrap()
        .confidence,
        Confidence::Translation
    );
}

#[test]
fn a_framework_s_requirers_prove_nothing() {
    let o = orig("SkyMenu", true);
    assert_eq!(
        classify_one(&o, "SkyMenu - RU", true, false, true)
            .unwrap()
            .confidence,
        Confidence::Translation
    );
    let v = classify_one(&o, "Weapon Pack for SkyMenu RU", true, false, true).unwrap();
    assert_eq!(v.confidence, Confidence::Maybe);
    assert_eq!(
        v.why,
        [
            "похоже на перевод соседнего мода",
            "название совпадает частично",
            "требует оригинал"
        ]
    );
    // Without the requirement a one-word name counts only at the start.
    assert_eq!(
        classify_one(&o, "Weapon Pack for SkyMenu RU", false, false, true),
        None
    );
    // A content mod (not a framework): the requirement decides a partial name.
    let c = orig("Northern Hearth - Homes and Inns", false);
    assert_eq!(
        classify_one(&c, "Northern Hearth RU", true, false, true)
            .unwrap()
            .confidence,
        Confidence::Translation
    );
    assert_eq!(
        classify_one(&c, "Northern Hearth RU", false, false, true)
            .unwrap()
            .confidence,
        Confidence::Maybe
    );
    // On a framework only the original as the only requirement counts.
    let f = orig("Menu Kit - Framework of Windows", true);
    assert_eq!(
        classify_one(&f, "Menu Kit RU", true, false, true)
            .unwrap()
            .confidence,
        Confidence::Maybe
    );
    assert_eq!(
        classify_one(&f, "Menu Kit RU", true, true, true)
            .unwrap()
            .confidence,
        Confidence::Translation
    );
}

#[test]
fn the_main_part_with_the_requirement_and_russian_only_names() {
    let o = orig("TruePanel - Panel Additions", false);
    let v = classify_one(&o, "TruePanel - MCM RU", true, true, true).unwrap();
    assert_eq!(v.confidence, Confidence::Translation);
    assert_eq!(
        v.why,
        [
            "название совпадает с основной частью названия оригинала",
            "требует оригинал"
        ]
    );
    assert_eq!(
        classify_one(&o, "TruePanel - MCM RU", false, false, true)
            .unwrap()
            .confidence,
        Confidence::Maybe
    );
    // A Russian-only title found through the requirement link.
    let v = classify_one(
        &orig("Northern Hearth", false),
        "Северный очаг",
        true,
        true,
        false,
    )
    .unwrap();
    assert_eq!(v.confidence, Confidence::Maybe);
    assert_eq!(v.why, ["требует оригинал", "найден по связи «требует»"]);
}

// ------------------------------------------------------------------------------ versions

#[test]
fn version_tokens_and_meaningless_versions() {
    assert_eq!(names::version_in("7.5c").as_deref(), Some("7.5c"));
    assert_eq!(names::version_in("for v2.8.6b").as_deref(), Some("2.8.6b"));
    assert_eq!(
        names::version_in("Перевод для версии 4.3.9.").as_deref(),
        Some("4.3.9")
    );
    assert_eq!(names::version_in("Требуется оригинал"), None);
    assert_eq!(names::version_in("Требуется 2 файла"), None);
    assert!(
        !names::meaningful("1")
            && !names::meaningful("v1")
            && !names::meaningful("")
            && !names::meaningful("d2025.11.19")
    );
    assert!(names::meaningful("1.0") && names::meaningful("13") && names::meaningful("4.4.0-RC3"));
    assert_eq!(names::normalize_version("v2.8.6.0b"), "2.8.6b");
    assert_eq!(names::normalize_version("2.0.4.0"), "2.0.4");
    assert_eq!(names::normalize_version("1.0"), "1");
}

#[test]
fn version_match_against_the_installed_version() {
    assert_eq!(
        version_match(Some("2.8.6b"), Some("2.8.6.0b")),
        VersionMatch::Same
    );
    assert_eq!(
        version_match(Some("2.0.4"), Some("2.0.4.0")),
        VersionMatch::Same
    );
    assert_eq!(
        version_match(Some("2.5.0"), Some("2.5.0.0")),
        VersionMatch::Same
    );
    assert_eq!(version_match(Some("7.0"), Some("7.1")), VersionMatch::Older);
    assert_eq!(
        version_match(Some("4.4.1"), Some("4.4.0")),
        VersionMatch::Newer
    );
    assert_eq!(
        version_match(Some("2.0"), Some("d2025.11.19")),
        VersionMatch::Unknown
    );
    assert_eq!(version_match(None, Some("1.0")), VersionMatch::Unknown);
    assert_eq!(version_match(Some("1.0"), None), VersionMatch::Unknown);
}

fn file(id: i64, version: &str, category: FileCategory, at: &str) -> CandidateFile {
    CandidateFile {
        file_id: id,
        name: format!("f{id}"),
        version: Some(version.into()),
        category,
        uploaded_at: Some(at.into()),
        size_bytes: None,
        description: String::new(),
    }
}

#[test]
fn for_version_prefers_notes_then_the_main_file_then_the_title_then_the_page() {
    let notes = [(98163, "7.5c".to_string()), (30379, "2.2.6".to_string())];
    assert_eq!(
        for_version(98163, &notes, None, "OStim RU MCM", Some("1")).as_deref(),
        Some("7.5c")
    );
    let other = [(30379, "2.2.6".to_string())];
    let files = [
        file(1, "1.1.9", FileCategory::Main, "2025-01-01T00:00:00Z"),
        file(2, "1.1.10", FileCategory::Main, "2025-12-30T00:00:00Z"),
        file(3, "9.9", FileCategory::Optional, "2026-01-01T00:00:00Z"),
    ];
    assert_eq!(
        for_version(62775, &other, Some(&files), "TrueHUD - MCM RU", Some("1")).as_deref(),
        Some("1.1.10")
    );
    let meaningless = [file(1, "1", FileCategory::Main, "2025-01-01T00:00:00Z")];
    assert_eq!(
        for_version(
            266,
            &[],
            Some(&meaningless),
            "Unofficial Patch - Russian - 4.3.8",
            Some("1")
        )
        .as_deref(),
        Some("4.3.8")
    );
    assert_eq!(for_version(266, &[], None, "USSEP RU", Some("1")), None);
    assert_eq!(
        for_version(266, &[], None, "USSEP RU", Some("1.0")).as_deref(),
        Some("1.0")
    );
    assert_eq!(
        for_version(266, &[], None, "USSEP RU", Some("v4.3.9c")).as_deref(),
        Some("4.3.9c")
    );
}

#[test]
fn candidates_are_ordered_translation_installed_same_version_newest_downloads() {
    let k = |t, i, s, u: Option<i64>, d: Option<i64>| OrderKey {
        translation: t,
        installed: i,
        same_version: s,
        updated_secs: u,
        downloads: d,
    };
    let mut v = [
        k(false, true, true, Some(9), Some(9)),
        k(true, false, false, Some(1), Some(1)),
        k(true, true, false, Some(1), Some(1)),
        k(true, true, true, Some(1), Some(1)),
        k(true, true, true, Some(5), Some(1)),
        k(true, true, true, Some(5), Some(7)),
    ];
    v.sort_by(order);
    assert_eq!(v[0], k(true, true, true, Some(5), Some(7)));
    assert_eq!(v[1], k(true, true, true, Some(5), Some(1)));
    assert_eq!(v[2], k(true, true, true, Some(1), Some(1)));
    assert_eq!(v[3], k(true, true, false, Some(1), Some(1)));
    assert_eq!(v[4], k(true, false, false, Some(1), Some(1)));
    assert_eq!(v[5], k(false, true, true, Some(9), Some(9)));
}

#[test]
fn results_serialize_in_the_contract_s_camel_case() {
    let r = ModSearch {
        state: SearchState::NotOriginal,
        checked_at: "2026-11-21T10:00:00.000Z".into(),
        original: Some(OriginalPage {
            title: "X".into(),
            version: None,
            adult: true,
        }),
        candidates: vec![Candidate {
            nexus_mod_id: 5,
            title: "X RU".into(),
            author: "a".into(),
            version: None,
            updated_at: None,
            adult: false,
            url: mod_page_url(5, false),
            confidence: Confidence::Maybe,
            why: vec![],
            requires_original: true,
            for_version: Some("1.2".into()),
            files: Some(vec![file(
                9,
                "1.2",
                FileCategory::Archived,
                "2026-01-01T00:00:00.000Z",
            )]),
            downloads: Some(3),
        }],
        note: None,
    };
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["state"], "not-original");
    assert_eq!(v["checkedAt"], "2026-11-21T10:00:00.000Z");
    let c = &v["candidates"][0];
    assert_eq!(
        (
            c["nexusModId"].as_i64(),
            c["confidence"].as_str(),
            c["requiresOriginal"].as_bool(),
            c["forVersion"].as_str()
        ),
        (Some(5), Some("maybe"), Some(true), Some("1.2"))
    );
    assert_eq!(c["files"][0]["category"], "archived");
    assert_eq!(c["files"][0]["fileId"], 9);
    assert_eq!(
        c["url"],
        "https://www.nexusmods.com/skyrimspecialedition/mods/5"
    );
    assert_eq!(serde_json::to_value(VersionMatch::Same).unwrap(), "same");
    let back: ModSearch = serde_json::from_value(v).unwrap();
    assert_eq!(back, r);
}

// ------------------------------------------------------------------------------ live review

fn conf(o: &OriginalNames, name: &str, req: bool, only: bool) -> Option<Confidence> {
    classify_one(o, name, req, only, true).map(|v| v.confidence)
}

#[test]
fn rule_1_a_sibling_mod_of_the_family_is_at_most_maybe() {
    // A substitution: the original's own word is missing, another one is there.
    let o = orig("Follower Chatter Expansion - Ilsabet", false);
    let v = classify_one(
        &o,
        "Follower Chatter Expansion - Vorana - Russian Translation",
        false,
        false,
        true,
    )
    .unwrap();
    assert_eq!(v.confidence, Confidence::Maybe);
    assert_eq!(v.why[0], "похоже на перевод соседнего мода");
    assert_eq!(
        conf(
            &o,
            "Follower Chatter Expansion - Ilsabet - Russian Translation",
            false,
            false
        ),
        Some(Confidence::Translation)
    );
    // Unless it requires the original.
    assert_eq!(
        conf(
            &o,
            "Follower Chatter Expansion - Vorana - Russian Translation",
            true,
            true
        ),
        Some(Confidence::Translation)
    );
    // A longer name in the same part.
    let a = orig("Harbor Map Markers - Updated with MCM", false);
    let v = classify_one(&a, "Harbor Map Markers Overhaul RU", false, false, true).unwrap();
    assert_eq!(
        (v.confidence, v.why[0].as_str()),
        (Confidence::Maybe, "похоже на перевод соседнего мода")
    );
    assert_eq!(
        conf(&a, "Harbor Map Markers RU", false, false),
        Some(Confidence::Translation)
    );
    // The parent of a generic part: «… - Settings Loader» vs the parent's translation.
    let l = orig("Letters Home - Settings Loader", false);
    assert_eq!(
        conf(&l, "Letters Home - Settings Loader RU", false, false),
        Some(Confidence::Translation)
    );
    let v = classify_one(&l, "Letters Home RU", false, false, true).unwrap();
    assert_eq!(
        (v.confidence, v.why[0].as_str()),
        (Confidence::Maybe, "похоже на перевод соседнего мода")
    );
}

#[test]
fn rule_2_generic_words_neither_share_nor_make_keys() {
    let l = orig("Letters Home - Settings Loader", false);
    assert_eq!(
        conf(&l, "Old Runes - Settings Loader RU", false, false),
        None
    );
    assert_eq!(
        name_keys("Letters Home - Settings Loader", None),
        ["Letters Home"]
    );
    let h = orig("Braided Locks - HDT SMP (Physics)", false);
    assert_eq!(conf(&h, "Armor of Vexx (HDT-SMP)", false, false), None);
    assert_eq!(
        name_keys("Braided Locks - HDT SMP (Physics)", None),
        ["Braided Locks"]
    );
    assert_eq!(
        conf(&h, "Braided Locks - HDT SMP RU", false, false),
        Some(Confidence::Translation)
    );
    let d = orig("Bone Saw Framework - Beasts by Moxa - CC Ice Wolf", false);
    assert_eq!(
        conf(
            &d,
            "HROTH - The Frost Giant - Beasts by Moxa RU",
            false,
            false
        ),
        None
    );
    // «NG» is generic, not another variant.
    assert_eq!(
        conf(&orig("Dodge Kit NG", false), "Dodge Kit RU", false, false),
        Some(Confidence::Translation)
    );
    assert_eq!(name_keys("Glow (patch hub)", None), ["Glow patch hub"]);
}

#[test]
fn rule_3_the_name_counts_only_at_the_start_or_as_a_whole_part() {
    let e = orig("Valor - MCM", false);
    assert_eq!(
        conf(
            &e,
            "GLORY - Grand Lodge Outfitters - Gilded Valor (RUS)",
            false,
            false
        ),
        None
    );
    assert_eq!(
        conf(&e, "Valor - MCM RU", false, false),
        Some(Confidence::Translation)
    );
    let p = orig("S.T.A.R.L.I.T - Lanterns", false);
    assert_eq!(
        conf(&p, "Clever NPC Lanterns - Russian", false, false),
        None
    );
    assert_eq!(
        conf(&p, "STARLIT - Lanterns RU", false, false),
        Some(Confidence::Translation)
    );
    let c = orig("CBBE 3BA", false);
    assert_eq!(
        conf(
            &c,
            "Wayfarer Scout Gear - Vanilla - CBBE - 3BA - UBE - BHUNP - Russian Translation",
            false,
            false
        ),
        None
    );
    // A whole part elsewhere counts for a name of two words or more.
    let w = orig("Arcanum Weave", false);
    assert_eq!(
        conf(&w, "[RUS] Arcanum Weave", false, false),
        Some(Confidence::Translation)
    );
    assert_eq!(
        conf(&w, "[RUS] Pack - Arcanum Weave", false, false),
        Some(Confidence::Maybe),
        "a word of its own"
    );
    assert_eq!(
        conf(&w, "[RUS] Pack - Arcanum Weave", true, true),
        Some(Confidence::Translation)
    );
    // Three other Latin words and no requirement: another mod.
    assert_eq!(
        conf(
            &w,
            "Arcanum Weave - Armor Pack for Followers and Bandits RU",
            false,
            false
        ),
        None
    );
    assert_eq!(
        conf(
            &w,
            "Arcanum Weave - Armor Pack for Followers and Bandits RU",
            true,
            true
        ),
        Some(Confidence::Translation)
    );
    // Scattered words of another mod with its own words are dropped.
    let g = orig("QMPL - Living Talk Framework (LTF)", false);
    assert_eq!(
        conf(&g, "OStim Living Talk Pack - Russian", false, false),
        None
    );
}

#[test]
fn rule_4_the_main_part_of_a_patch_names_its_parent() {
    let g = orig("Gorehound - Herbalist and Gourmand Patch", false);
    assert!(g.patch_of_parent);
    assert_eq!(
        conf(
            &g,
            "Gorehound - A Companion Mod (Russian Translation)",
            false,
            false
        ),
        None
    );
    assert_eq!(
        name_keys("Gorehound - Herbalist and Gourmand Patch", None),
        ["Herbalist and Gourmand Patch"]
    );
    let h = orig("Glow (patch hub)", false);
    assert_eq!(
        conf(&h, "Official Romance Plus Patch Hub RUS", false, false),
        None
    );
    assert_eq!(
        conf(&h, "Glow - Patch Hub RU", false, false),
        Some(Confidence::Translation)
    );
    let d = orig("Hall of Heroes - Additional Display Patches", false);
    assert_eq!(
        conf(
            &d,
            "Unofficial Frostfall Edition Patch - Russian",
            false,
            false
        ),
        None
    );
    assert_eq!(
        conf(&d, "Hall of Heroes RU", false, false),
        None,
        "the parent's translation"
    );
    // Not a patch: the main part still counts.
    let n = orig("Northern Hearth - Homes and Inns", false);
    assert!(!n.patch_of_parent);
    assert_eq!(
        conf(&n, "Northern Hearth RU", false, false),
        Some(Confidence::Maybe)
    );
}

#[test]
fn rule_5_the_original_of_a_russian_page_is_the_fitting_requirement() {
    let reqs = [
        (22854, "powerofthree's Papyrus Extender".to_string()),
        (5000, "Hidden Quests of Skyrim".to_string()),
    ];
    assert_eq!(
        names::pick_original("Hidden Quests of Skyrim - Russian", &reqs),
        Some((5000, "Hidden Quests of Skyrim".to_string()))
    );
    assert_eq!(
        names::pick_original("Hidden Quests of Skyrim - Russian", &reqs[..1]),
        None
    );
    let skse = [(30379, "Skyrim Script Extender (SKSE64)".to_string())];
    assert_eq!(
        names::pick_original("Hidden Quests of Skyrim - Russian", &skse),
        None,
        "«Skyrim» alone is no fit"
    );
    let sun = [
        (12604, "SkyMenu".to_string()),
        (39414, "SunBlade Survival and needs".to_string()),
    ];
    assert_eq!(
        names::pick_original("SunBlade Survival and Needs - Russian", &sun).map(|x| x.0),
        Some(39414)
    );
    let qdm = [
        (30379, "Skyrim Script Extender (SKSE64)".to_string()),
        (
            51614,
            "Quick Directional Movement - Modern Third Person".to_string(),
        ),
    ];
    assert_eq!(
        names::pick_original("QDM RU", &qdm).map(|x| x.0),
        Some(51614)
    );
}

#[test]
fn rule_6_for_version_takes_the_title_before_the_files() {
    let files = [file(1, "2.0.0", FileCategory::Main, "2026-01-01T00:00:00Z")];
    assert_eq!(
        for_version(
            7,
            &[],
            Some(&files),
            "Sentry - A Gear Overhaul 3.2.0 - Russian Translation",
            Some("1")
        )
        .as_deref(),
        Some("3.2.0")
    );
    let notes = [(7, "для 3.1.0".to_string())];
    assert_eq!(
        for_version(7, &notes, Some(&files), "Sentry 3.2.0 RU", None).as_deref(),
        Some("3.1.0")
    );
    assert_eq!(
        for_version(7, &[], Some(&files), "Sentry RU v1", Some("1")).as_deref(),
        Some("2.0.0"),
        "a meaningless v1 in the title"
    );
}

#[test]
fn markers_keep_their_case_dotted_acronyms_join_and_acronyms_name_the_mod() {
    let v = classify_one(
        &orig("Ember Cloaks LEGACY", false),
        "Ember Cloaks RU",
        false,
        false,
        true,
    )
    .unwrap();
    assert_eq!(
        v.why[0],
        "у оригинала в названии «LEGACY», у этого мода — нет"
    );
    assert_eq!(
        names::tokens("S.T.A.R.L.I.T - Lanterns"),
        ["starlit", "lantern"]
    );
    assert_eq!(names::acronyms("S.T.A.R.L.I.T - Lanterns"), ["STARLIT"]);
    assert_eq!(names::tokens("A B Mod - Mr. Smith"), ["mr", "smith"]);
    // An acronym names the mod from its main part or as a part of its own, not inside another.
    assert_eq!(names::name_acronyms("GNR - Grand Northern Roads"), ["GNR"]);
    assert_eq!(names::name_acronyms("Grand Northern Roads - GNR"), ["GNR"]);
    assert_eq!(names::name_acronyms("Grand Northern Roads (GNR)"), ["GNR"]);
    assert!(names::name_acronyms("Ember Roads - Paths of the GNR Valley").is_empty());
    assert_eq!(
        name_keys("Ember Roads - Paths of the GNR Valley", None),
        ["Ember Roads", "Paths of the GNR Valley"]
    );
}

// ------------------------------------------------------------------------------ last round

#[test]
fn a_word_of_its_own_without_the_requirement_is_another_mod_of_the_family() {
    let o = orig("Companion Talk Expansion", false);
    let v = classify_one(&o, "Companion Talk Expansion - Vela RU", false, false, true).unwrap();
    assert_eq!(v.confidence, Confidence::Maybe);
    assert_eq!(v.why[0], "похоже на перевод соседнего мода");
    let v = classify_one(&o, "Companion Talk Expansion - Vela RU", true, true, true).unwrap();
    assert_eq!(v.confidence, Confidence::Translation);
    assert_eq!(
        v.why,
        [
            "в названии есть название оригинала и другие слова",
            "требует оригинал"
        ]
    );
    assert_eq!(
        conf(&o, "Companion Talk Expansion RU", false, false),
        Some(Confidence::Translation)
    );
}

/// Invented titles shaped like true translations of the live run: their extra words are
/// language, version and generic words only, so they stay translations without a requirement.
#[test]
fn true_translations_of_the_live_run_stay_translations() {
    for (original, title) in [
        (
            "Arcanum Weave - A Magic Overhaul",
            "Arcanum Weave - A Magic Overhaul - Russian translation - ver 2.5.0",
        ),
        (
            "Kestrel's Companion Framework",
            "Kestrel's Companion Framework - Russian Translate for v2.8.6b",
        ),
        (
            "Pathfinder - Navmesh Fixes",
            "Pathfinder - Navmesh Fixes (RUS) 1.8.3",
        ),
        (
            "Warden - An Equipment Overhaul",
            "Warden - An Equipment Overhaul 3.2.0 - Russian Translation",
        ),
        (
            "Smarter Third Person Selection",
            "Smarter Third Person Selection - STPS RU",
        ),
        (
            "Smarter Third Person Selection - STPS",
            "Smarter Third Person Selection - STPS RU",
        ),
        ("Smarter Third Person Selection", "STPS RU"),
        (
            "Finesse - Accurate Melee Collisions",
            "Finesse - Accurate Melee Collisions RU",
        ),
        ("Hood Toggle 2", "Hood Toggle 2 Rus"),
        (
            "Morrowind Interaction Icons",
            "Morrowind Interaction Icons - RUS",
        ),
        ("Frozen Shocking Burning", "Frozen Shocking Burning - RUS"),
        ("Extended Rumors ESL", "Extended Rumors RU"),
        (
            "TrueView - View Additions",
            "TrueView - View Additions - MCM RU",
        ),
    ] {
        let v = classify_one(&orig(original, false), title, false, false, true);
        assert_eq!(
            v.as_ref().map(|v| v.confidence),
            Some(Confidence::Translation),
            "{original} → {title}: {v:?}"
        );
    }
    let v = classify_one(
        &orig("Smarter Third Person Selection", false),
        "STPS RU",
        false,
        false,
        true,
    )
    .unwrap();
    assert_eq!(v.why, ["название — сокращение оригинала («STPS»)"]);
    // A long optional tail: a translation with the requirement, «maybe» without it.
    let o = orig("Serene Dialogue Add-On", false);
    let t = "Serene Dialogue Add-On 4.4.1 SE - Russian Translation (Optional Russian Voice Acting)";
    assert_eq!(conf(&o, t, true, true), Some(Confidence::Translation));
    assert_eq!(conf(&o, t, false, false), Some(Confidence::Maybe));
}

#[test]
fn a_separate_acronym_is_an_alias_only_when_it_spells_the_main_part() {
    let name = "QMPL - Living Talk Framework (LTF)";
    assert_eq!(names::name_acronyms(name), ["QMPL"]);
    assert_eq!(name_keys(name, None), ["QMPL", "Living Talk Framework"]);
    let o = orig(name, false);
    let v = classify_one(&o, "LTF Talks RU", false, false, true).unwrap();
    assert_eq!(v.confidence, Confidence::Maybe, "{v:?}");
    assert!(!v.why.iter().any(|w| w.contains("сокращение")), "{v:?}");
    // The initials of the main part still are.
    assert_eq!(
        names::name_acronyms("Unofficial Skyrim Special Edition Patch - USSEP"),
        ["USSEP"]
    );
    assert_eq!(
        names::name_acronyms("Unofficial Frostfall Edition Patch - UFEP"),
        ["UFEP"]
    );
    assert_eq!(names::name_acronyms("Grand Northern Roads (GNR)"), ["GNR"]);
    assert_eq!(names::name_acronyms("Mod of the Year - MOTY"), ["MOTY"]);
    assert!(names::name_acronyms("Grand Northern Roads - NRX").is_empty());
    assert_eq!(names::initials("Legacy of the Dragonborn"), ["lotd", "ld"]);
}
