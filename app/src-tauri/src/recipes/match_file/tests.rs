//! The matching rules on invented pages (names and numbers in the shapes Nexus gives them).

use super::*;

const PAGE: i64 = 4321;

fn file(file_id: i64, name: &str, version: &str, kind: FileKind, date: i64) -> PageFile {
    PageFile {
        file_id,
        name: name.into(),
        version: Some(version.to_string()).filter(|v| !v.is_empty()),
        kind,
        date: Some(date),
        uri: format!("{name}-{PAGE}-{}-{date}.7z", version.replace('.', "-")),
        sqid: Some(format!("Qx{file_id}yZ")),
        bytes: Some(1000),
    }
}

/// 101 Sky Widgets 2.0 (main), 102 Patch 2.0 (optional), 103 Sky Widgets 1.5 (old), 104 Sky
/// Widgets 1.0 (archived), 105 Sky Widgets 0.9 (removed).
fn page() -> Vec<PageFile> {
    vec![
        file(101, "Sky Widgets", "2.0", FileKind::Main, 1_760_000_500),
        file(102, "Sky Widgets - Patch", "2.0", FileKind::Optional, 1_760_000_600),
        file(103, "Sky Widgets", "1.5", FileKind::Old, 1_750_000_000),
        file(104, "Sky Widgets", "1.0", FileKind::Archived, 1_740_000_000),
        file(105, "Sky Widgets", "0.9", FileKind::Removed, 1_730_000_000),
    ]
}

fn want<'a>() -> Want<'a> {
    Want {
        page: PAGE,
        ..Want::default()
    }
}

/// (state, how, file id, suggested).
fn short(m: &Match, files: &[PageFile]) -> (State, Option<How>, Option<i64>, Option<i64>) {
    (m.state, m.how, m.file.map(|i| files[i].file_id), m.suggested)
}

fn fits(m: &Match, files: &[PageFile]) -> Vec<i64> {
    m.fitting.iter().map(|&i| files[i].file_id).collect()
}

#[test]
fn the_known_file_id_says_where_the_file_is() {
    let p = page();
    for (id, state, suggested, note) in [
        (101, State::Ok, None, None),
        (102, State::Ok, None, None),
        (103, State::Old, None, Some(NOTE_OLD)),
        (104, State::Archived, Some(101), Some(NOTE_ARCHIVED)),
        (105, State::Removed, Some(101), Some(NOTE_REMOVED)),
    ] {
        // The version and the archive say something else: the id is stronger.
        let w = Want { file_id: Some(id), archive: Some("Other-1-1.7z"), version: Some("9.9"), ..want() };
        let m = match_file(&w, &p);
        assert_eq!(short(&m, &p), (state, Some(How::FileId), Some(id), suggested), "{id}");
        assert_eq!(m.notes, note.map(str::to_string).into_iter().collect::<Vec<_>>());
        assert_eq!(fits(&m, &p), [id]);
    }
}

#[test]
fn a_known_file_that_is_gone_is_not_replaced_by_a_version() {
    let p = page();
    // Version 2.0 would fit two files, 1.5 one: neither is taken.
    for v in ["2.0", "1.5"] {
        let w = Want { file_id: Some(999), version: Some(v), archive: Some("Sky Widgets-4321-1-0-1700000000.7z"), ..want() };
        let m = match_file(&w, &p);
        assert_eq!(short(&m, &p), (State::Removed, None, None, Some(101)));
        assert_eq!(m.notes, ["Файла с номером 999, который стоит у вас, среди файлов страницы больше нет."]);
        assert!(m.fitting.is_empty());
    }
    // Its archive's name is on the page all the same: found by it, said so.
    let name = p[2].uri.to_uppercase();
    let m = match_file(&Want { file_id: Some(999), archive: Some(&name), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Old, Some(How::ArchiveName), Some(103), None));
    assert_eq!(m.notes, ["Файла с номером 999 из сборки на странице нет: файл найден по имени архива.", NOTE_OLD]);
    // An empty page: removed, nothing to offer.
    let m = match_file(&Want { file_id: Some(7), ..want() }, &[]);
    assert_eq!(short(&m, &[]), (State::Removed, None, None, None));
}

#[test]
fn the_archives_name_by_itself_its_sqid_or_its_upload_time() {
    let p = page();
    let found = |archive: &str| {
        let m = match_file(&Want { archive: Some(archive), ..want() }, &p);
        (m.file.map(|i| p[i].file_id), m.how)
    };
    let by = Some(How::ArchiveName);
    // The very name, in any case.
    assert_eq!(found("sky widgets - patch-4321-2-0-1760000600.7Z"), (Some(102), by));
    // The Nexus app's name: the sqid after its time word, the exact letters.
    assert_eq!(found("Sky Widgets 4321 1.5 2026-08-21T17-31Z Qx103yZ.rar"), (Some(103), by));
    assert_eq!(found("Renamed 2026-08-21T17-31Z Qx104yZ.zip"), (Some(104), by));
    assert_eq!(found("Sky Widgets 1.5 Qx103yZ.zip"), (Some(103), by), "a long sqid without the time word");
    assert_eq!(found("Sky Widgets 4321 3.3 2026-08-21T17-31Z qx103yz.rar").0, None, "another sqid");
    // The site's name under another title: its upload time.
    assert_eq!(found("Sky Widgets SE (renamed)-4321-1-0-1740000000.rar"), (Some(104), by));
    assert_eq!(found("1_Sky Widgets-4321-2-0-1760000500.7z"), (Some(101), by), "MO2's numbered copy");
    // A second download of it.
    assert_eq!(found("Sky Widgets - Patch-4321-2-0-1760000600 (1).7z"), (Some(102), by));
    assert_eq!(found("Anything-4321-1-0-1740000000(2).zip"), (Some(104), by));
    assert_eq!(found("Sky Widgets 4321 1.5 2026-08-21T17-31Z Qx103yZ (12).rar"), (Some(103), by));
    assert_eq!(found("Sky Widgets 4321 1.5 (1).7z"), (Some(103), Some(How::NameVersion)));
    assert_eq!(found("Sky Widgets-4321-9-9-1111111111.7z").0, None);
    assert_eq!(found("Sky Widgets-4321-9-9-17600005.7z").0, None, "too short for a time");
    // A short sqid only after the time word.
    let mut q = page();
    q[0].sqid = Some("main".into());
    let m = match_file(&Want { archive: Some("Widgets main.7z"), ..want() }, &q);
    assert_eq!(m.state, State::NotFound);
    let m = match_file(&Want { archive: Some("Widgets 4321 2 2026-08-21T17-31Z main.7z"), ..want() }, &q);
    assert_eq!(short(&m, &q), (State::Ok, by, Some(101), None));
    // The number in the page's own file name counts too (it differs from the date now and then).
    q[1].date = Some(1_760_000_601);
    let m = match_file(&Want { archive: Some("Any-4321-2-0-1760000600.7z"), ..want() }, &q);
    assert_eq!(m.file, Some(1));
    // No sqid, no date: nothing to compare.
    q[1].sqid = None;
    q[1].date = None;
    q[1].uri = "patch.7z".into();
    let m = match_file(&Want { archive: Some("patch.7z"), ..want() }, &q);
    assert_eq!(m.file, Some(1), "an old name without a time");
}

#[test]
fn several_files_under_one_archive_name() {
    let mut p = vec![
        file(1, "Pack", "1.0", FileKind::Archived, 1_700_000_000),
        file(2, "Pack", "1.1", FileKind::Old, 1_710_000_000),
        file(3, "Pack", "1.2", FileKind::Main, 1_720_000_000),
    ];
    for f in &mut p {
        f.uri = "Pack.7z".into();
    }
    // The version tells them apart.
    let m = match_file(&Want { archive: Some("pack.7z"), version: Some("1.1.0.0"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Old, Some(How::ArchiveName), Some(2), None));
    assert_eq!(fits(&m, &p), [2, 3, 1], "the found one first, then the newest");
    // Else the only one still current, said so.
    let m = match_file(&Want { archive: Some("pack.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Ok, Some(How::ArchiveName), Some(3), None));
    assert!(m.notes[0].starts_with("Таких файлов на странице 3: взят единственный"), "{:?}", m.notes);
    // Else the user picks.
    p[2].kind = FileKind::Archived;
    p[1].kind = FileKind::Archived;
    let m = match_file(&Want { archive: Some("pack.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Choose, None, None, None));
    assert_eq!(fits(&m, &p), [3, 2, 1]);
    assert_eq!(m.notes, ["Подходят 3 файла: выберите, какой стоит у вас."]);
}

#[test]
fn name_and_version_of_the_archives_name() {
    let p = page();
    let m = match_file(&Want { archive: Some("sky_widgets - PATCH 4321 v2.0.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Ok, Some(How::NameVersion), Some(102), None));
    assert!(m.notes.is_empty());
    let m = match_file(&Want { archive: Some("Sky Widgets 4321 1.0.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Archived, Some(How::NameVersion), Some(104), Some(101)));
    // The site's form without a time; dashes for dots, MO2-like padding.
    let mut q = page();
    q[2].version = Some("V1.5.0-RC3".into());
    let m = match_file(&Want { archive: Some("Sky Widgets-4321-1-5-0-RC3.7z"), ..want() }, &q);
    assert_eq!(short(&m, &q), (State::Old, Some(How::NameVersion), Some(103), None));
    // An upload's mark nobody on the page has: found, but said.
    let m = match_file(&Want { archive: Some("Sky Widgets-4321-1-5-1699999999.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Old, Some(How::NameVersion), Some(103), None));
    assert_eq!(m.notes, [NOTE_OTHER_UPLOAD, NOTE_OLD]);
    // Another page's archive says nothing here.
    let m = match_file(&Want { archive: Some("Sky Widgets 9999 1.5.7z"), ..want() }, &p);
    assert_eq!((m.state, m.how), (State::NotFound, None));
    assert_eq!(m.notes, ["На странице нет файла с таким именем архива: есть 2.0, 1.5."]);
    // Two files of the name and version: the only current one; else the user picks among them.
    let mut twice = page();
    twice.push(file(106, "Sky Widgets", "2.0", FileKind::Archived, 1_759_000_000));
    let m = match_file(&Want { archive: Some("Sky Widgets 4321 2.0.7z"), ..want() }, &twice);
    assert_eq!(short(&m, &twice), (State::Ok, Some(How::NameVersion), Some(101), None));
    assert_eq!(fits(&m, &twice), [101, 106]);
    twice[5].kind = FileKind::Misc;
    let m = match_file(&Want { archive: Some("Sky Widgets 4321 2.0.7z"), ..want() }, &twice);
    assert_eq!(short(&m, &twice), (State::Choose, None, None, None));
    assert_eq!((fits(&m, &twice), m.notes), (vec![101, 106], vec!["Подходят 2 файла версии 2.0: выберите, какой стоит у вас.".to_string()]));
}

#[test]
fn the_version_alone_is_a_guess() {
    let p = page();
    let with = |v: &str| match_file(&Want { version: Some(v), ..want() }, &p);
    for (v, id, state) in [("1.5", 103, State::Old), ("V1.5", 103, State::Old), ("1.5.0.0", 103, State::Old), ("f1.5", 103, State::Old), ("1.0", 104, State::Archived), ("1", 104, State::Archived)] {
        let m = with(v);
        assert_eq!((m.state, m.how, m.file.map(|i| p[i].file_id)), (state, Some(How::Version), Some(id)), "{v}");
        assert_eq!(m.notes[0], NOTE_GUESS);
    }
    // Several current ones: the user picks; the fitting ones first.
    let m = with("2.0");
    assert_eq!(short(&m, &p), (State::Choose, None, None, None));
    assert_eq!(fits(&m, &p), [102, 101]);
    assert_eq!(m.notes, ["Подходят 2 файла версии 2.0: выберите, какой стоит у вас."]);
    // Several, one of them neither archived nor old.
    let mut q = page();
    q[1].kind = FileKind::Old;
    let m = match_file(&Want { version: Some("2.0"), ..want() }, &q);
    assert_eq!(short(&m, &q), (State::Ok, Some(How::Version), Some(101), None));
    assert!(m.notes[0].starts_with("Файл найден по версии. Таких файлов на странице 2"), "{:?}", m.notes);
    // Several, none of them current.
    q[0].kind = FileKind::Archived;
    let m = match_file(&Want { version: Some("2.0"), ..want() }, &q);
    assert_eq!((m.state, fits(&m, &q)), (State::Choose, vec![102, 101]));
    // The same spelling wins over the same number.
    let mut q = page();
    q[0].version = Some("2".into());
    let m = match_file(&Want { version: Some("2"), ..want() }, &q);
    assert_eq!(short(&m, &q), (State::Ok, Some(How::Version), Some(101), None));
    // MO2's date is no version; the archive's name has one.
    let m = match_file(&Want { version: Some("d2026.10.31.0"), archive: Some("Widgets renamed 4321 1.5.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Old, Some(How::Version), Some(103), None));
    // The mod's own version first, then the archive's.
    let m = match_file(&Want { version: Some("7.7"), archive: Some("Widgets renamed 4321 1.5.7z"), ..want() }, &p);
    assert_eq!(m.file, Some(2));
    // A file without a version never fits one.
    let mut q = page();
    for f in &mut q {
        f.version = None;
    }
    let m = match_file(&Want { version: Some("1.5"), ..want() }, &q);
    assert_eq!(short(&m, &q), (State::NotFound, None, None, Some(101)));
    assert_eq!(m.notes, ["На странице нет файла версии 1.5."]);
}

#[test]
fn nothing_fits_or_nothing_is_known() {
    let p = page();
    let m = match_file(&Want { version: Some("3.0"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::NotFound, None, None, Some(101)));
    assert_eq!(m.notes, ["На странице нет файла версии 3.0: есть 2.0, 1.5."]);
    assert!(m.fitting.is_empty());
    let many: Vec<PageFile> = (0..7).map(|i| file(i + 1, "F", &format!("1.{i}"), FileKind::Old, 1_700_000_000 + i)).collect();
    let m = match_file(&Want { version: Some("3.0"), ..want() }, &many);
    assert_eq!(m.notes, ["На странице нет файла версии 3.0: есть 1.6, 1.5, 1.4, 1.3 и ещё 3."]);
    assert_eq!(m.suggested, None, "no main file, no suggestion");
    for v in [None, Some(" "), Some("d2026.10.31.0")] {
        let m = match_file(&Want { version: v, archive: Some(" "), ..want() }, &p);
        assert_eq!((short(&m, &p), &m.notes[..]), ((State::Choose, None, None, None), &[NOTE_NO_CLUE.to_string()][..]));
    }
    let m = match_file(&Want { version: Some("1.0"), ..want() }, &[]);
    assert_eq!((m.state, &m.notes[..]), (State::NotFound, &[NOTE_NO_FILES.to_string()][..]));
}

#[test]
fn the_users_pick_is_stronger_and_a_wrong_one_is_ignored() {
    let p = page();
    let w = Want { picked: Some(103), file_id: Some(104), ..want() };
    let m = match_file(&w, &p);
    assert_eq!(short(&m, &p), (State::Old, Some(How::User), Some(103), None));
    assert_eq!(fits(&m, &p), [103, 104], "what the rules find stays an option");
    assert_eq!(m.notes, [NOTE_OLD]);
    // An archived pick: its state, no suggestion.
    let m = match_file(&Want { picked: Some(104), version: Some("2.0"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Archived, Some(How::User), Some(104), None));
    assert_eq!(fits(&m, &p), [104, 102, 101]);
    // Not a file of this page.
    let m = match_file(&Want { picked: Some(555), file_id: Some(101), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Ok, Some(How::FileId), Some(101), None));
    assert_eq!(m.notes, ["Выбранного файла (номер 555) нет среди файлов страницы: выбор не учтён."]);
}

/// The suggestion for file `gone` of `p` (found by its id).
fn suggested_for(p: &[PageFile], gone: i64) -> Option<i64> {
    match_file(&Want { file_id: Some(gone), ..want() }, p).suggested
}

#[test]
fn a_suggestion_is_a_newer_current_file_of_the_same_title() {
    // A page like the one of the live check: two archived files, each with its own line.
    let p = vec![
        file(1, "Night Voices - Update", "1.4.0", FileKind::Archived, 1_700_000_000),
        file(2, "Night Voices - Player Voices - Fomod", "1.5.1", FileKind::Archived, 1_700_000_100),
        file(3, "Night Voices", "1.5.0-bsa", FileKind::Main, 1_720_000_000),
        file(4, "Night Voices - Player Voices - Fomod", "1.5.2", FileKind::Optional, 1_710_000_000),
        file(5, "Night Voices - Player Voices - Fomod", "1.6.0", FileKind::Old, 1_730_000_000),
        file(6, "Night Voices - Player Voices - Fomod", "1.6.1", FileKind::Removed, 1_731_000_000),
    ];
    assert_eq!(suggested_for(&p, 2), Some(4), "an optional file of the title; never old or removed");
    assert_eq!(suggested_for(&p, 1), None, "no current file of that title: no other main instead");
    // Separators and case aside; the newest of the title first; only a newer one.
    let p = vec![
        file(1, "Widgets SE", "1.0", FileKind::Archived, 1_700_000_000),
        file(2, "Widgets-SE", "1.1", FileKind::Main, 1_710_000_000),
        file(3, "widgets se", "1.2", FileKind::Update, 1_715_000_000),
        file(4, "Textures", "3.0", FileKind::Main, 1_720_000_000),
        file(7, "Widgets SE", "0.9", FileKind::Misc, 1_690_000_000),
    ];
    assert_eq!(suggested_for(&p, 1), Some(3));
    let mut older = p.clone();
    for f in &mut older[1..3] {
        f.date = Some(1_600_000_000);
    }
    assert_eq!(suggested_for(&older, 1), None, "older files of the title are no replacement");
    // An unknown upload time: any of the title.
    older[0].date = None;
    assert_eq!(suggested_for(&older, 1), Some(7));
    // Found and fine: nothing to suggest.
    assert_eq!(match_file(&Want { file_id: Some(2), ..want() }, &p).suggested, None);
}

#[test]
fn a_files_own_version_is_no_part_of_its_title() {
    let pair = |gone: (&str, &str), new: (&str, &str)| {
        let p = vec![
            file(1, gone.0, gone.1, FileKind::Archived, 1_700_000_000),
            file(2, new.0, new.1, FileKind::Main, 1_710_000_000),
            file(3, "Other Things", "1.0", FileKind::Optional, 1_720_000_000),
        ];
        suggested_for(&p, 1)
    };
    assert_eq!(pair(("Papyrus Tweaks 4.1.1", "4.1.1"), ("Papyrus Tweaks 4.2.0", "4.2.0")), Some(2));
    assert_eq!(pair(("Papyrus Tweaks v4.1.1", "4.1.1"), ("Papyrus Tweaks", "v4.2.0")), Some(2), "a leading v");
    assert_eq!(pair(("Tweaks 2.0 - Lite", "V2.0"), ("Tweaks 2.1 - Lite", "2.1")), Some(2), "in the middle");
    assert_eq!(pair(("Tweaks 2.0 - Lite", "2.0"), ("Tweaks 2.1", "2.1")), None, "another title");
    // The version's words must stand together; a title of nothing but its version is no title.
    assert_eq!(pair(("Mod 1 Patch 2", "1.2"), ("Mod 3 Patch 4", "3.4")), None);
    assert_eq!(pair(("1.5.1", "1.5.1"), ("1.5.2", "1.5.2")), None);
    assert_eq!(title_key("Mod 1 Patch 2", Some("1.2")).as_deref(), Some("mod 1 patch 2"));
    assert_eq!(title_key("Mod 1.2 Patch 1.2", Some("v1.2")).as_deref(), Some("mod 1 2 patch"), "the last place");
    assert_eq!((title_key("1.5.1", Some("1.5.1")), title_key("--", None)), (None, None));
    assert_eq!(title_key("Mod", Some("")).as_deref(), Some("mod"));
}

#[test]
fn a_file_not_on_the_page_takes_its_title_from_the_archive_or_none() {
    let p = vec![
        file(2, "Widgets SE", "1.1", FileKind::Main, 1_710_000_000),
        file(3, "Widgets SE", "1.2", FileKind::Optional, 1_690_000_000),
        file(4, "Textures", "3.0", FileKind::Main, 1_720_000_000),
    ];
    let gone = |w: Want<'_>| {
        let m = match_file(&w, &p);
        (m.state, m.suggested)
    };
    // Its archive's name of this page: the title, the version and the upload time it tells.
    let named = "Widgets SE-4321-1-0-1700000000.7z";
    assert_eq!(gone(Want { file_id: Some(9), archive: Some(named), ..want() }), (State::Removed, Some(2)));
    assert_eq!(gone(Want { version: Some("5.0"), archive: Some(named), ..want() }), (State::NotFound, Some(2)));
    let later = "Widgets SE-4321-1-0-1715000000.7z";
    assert_eq!(gone(Want { file_id: Some(9), archive: Some(later), ..want() }).1, None, "nothing newer");
    let app = "Widgets SE 4321 1.0 2026-08-21T17-31Z Qnope0000.7z";
    assert_eq!(gone(Want { file_id: Some(9), archive: Some(app), ..want() }).1, Some(2), "no time: the newest of the title");
    // Another page's archive, or none: the page's only current main file, when there is one.
    for archive in [None, Some("Widgets SE-9999-1-0-1700000000.7z")] {
        assert_eq!(gone(Want { file_id: Some(9), archive, ..want() }), (State::Removed, None), "two main files");
    }
    let one: Vec<PageFile> = p.iter().filter(|f| f.file_id != 4).cloned().collect();
    let m = match_file(&Want { file_id: Some(9), ..want() }, &one);
    assert_eq!((m.state, m.suggested), (State::Removed, Some(2)));
    let m = match_file(&Want { version: Some("9.9"), ..want() }, &one);
    assert_eq!((m.state, m.suggested), (State::NotFound, Some(2)));
}

#[test]
fn a_storage_path_is_no_archive_name() {
    let mut p = page();
    p[0].uri = "c4/5f/44/c45f44dc-f4c2-40ec-ae90-636e67bdb130".into();
    p[1].uri = r"ab\cd".into();
    // The same text in the build is no archive name either; the sqid and the time still find it.
    let m = match_file(&Want { archive: Some("c4/5f/44/c45f44dc-f4c2-40ec-ae90-636e67bdb130"), ..want() }, &p);
    assert_eq!((m.state, m.how), (State::NotFound, None));
    let m = match_file(&Want { archive: Some("Widgets 4321 2.0 2026-08-21T17-31Z Qx101yZ.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Ok, Some(How::ArchiveName), Some(101), None));
    let m = match_file(&Want { archive: Some("Anything-4321-2-0-1760000600.7z"), ..want() }, &p);
    assert_eq!(short(&m, &p), (State::Ok, Some(How::ArchiveName), Some(102), None));
}

#[test]
fn names_and_versions_compared() {
    assert!(same_name("Sky_Widgets - SE", "sky widgets se"));
    assert!(!same_name("Sky Widgets", "Sky Widgets 2") && !same_name("--", "_"));
    assert!(same_name("Мод — Тест", "мод тест"));
    assert_eq!(plain_version(" V1.2B "), "1.2b");
    assert_eq!(loose_version("1.6.4.0"), loose_version("v1.6.4"));
    assert_eq!(loose_version("4.4.0.RC3"), loose_version("4.4.0-rc3"));
    assert_ne!(loose_version("1.10"), loose_version("1.1"));
    assert_ne!(loose_version("1.2a"), loose_version("1.2b"));
    assert_eq!((site_time("A-1-1-1700000000.7z"), site_time("A-1-1-170.7z"), site_time("A.7z")), (Some(1_700_000_000), None, None));
    for (name, bare) in [("a (1).7z", "a.7z"), ("a(10).7z", "a.7z"), ("a (100).7z", "a (100).7z"), ("a (x).7z", "a (x).7z"), ("(1).7z", "(1).7z"), ("a", "a"), ("Мод (2)", "Мод")] {
        assert_eq!(without_copy_number(name), bare);
    }
    assert!(is_app_time("2026-08-21T17-31Z") && !is_app_time("2026-08-21") && !is_app_time("Qx103yZabcdefghijkl"));
    assert_eq!((stem("a.b.7z"), stem("a"), stem(".7z"), stem("Мод 1.архив")), ("a.b", "a", ".7z", "Мод 1.архив"));
}
