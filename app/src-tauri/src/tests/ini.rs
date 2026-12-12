//! «INI» (design note §12, e2e 9–13): the list of a fake instance (profile INIs, a plugin INI,
//! SKSE / MCM / distributor / Overwrite INIs, a losing copy), documents with the chain, defaults
//! and issues, profile and mod edits with their timeline events and undo, `INI_CHANGED` and the
//! re-applied plan, refusals (losing copy, hard link, read-only attribute, guards, MO2, the
//! game, a DXMod task), My Games INIs; plus ignored read-only runs on the owner's build.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::api::{TimelineEventKind, TimelineQuery};
use crate::ini::model::*;

/// The fake instance plus INIs (mods ascending: SKSE64, Base Mod (BaseMod.esm, active), Off Mod
/// (disabled), Patch Mod (Patch.esp), Broken Mod, Tools Mod):
/// - profile: `Skyrim.ini` (Custom overrides FOV, BaseMod.ini overrides Papyrus logging, an
///   archive name that does not exist), `SkyrimPrefs.ini` (`[NavMesh]` twice, `bSAOEnable` that
///   BaseMod.ini also sets), `SkyrimCustom.ini`;
/// - the game folder: `Skyrim_Default.ini`, `Skyrim\SkyrimPrefs.ini`, `High.ini`;
/// - mods: `BaseMod.ini` (plugin INI; also a SkyrimPrefs key no other file has),
///   `SKSE\Plugins\Tweaks.ini` in Base Mod (loses) and Patch Mod (wins; author comments, an
///   inline comment, LF, no final newline), `SKSE\Plugins\Huge.ini` (more than a million lines),
///   `MCM\Settings\Patch.ini`, a distributor file; Overwrite: `SKSE\Plugins\Over.ini`; the game's
///   Data: `SKSE\Plugins\GameSide.ini`.
fn ini_instance(name: &str) -> Fake {
    let f = fake_instance(name);
    let p = &f.profile;
    write(
        &p.join("Skyrim.ini"),
        "[General]\r\nsLanguage=RUSSIAN\r\n\r\n[Display]\r\nfDefaultWorldFOV=100\r\nfGamma=1.0\r\n\r\n[Papyrus]\r\nbEnableLogging=0\r\n\r\n\
         [Archive]\r\nsResourceArchiveList=Skyrim - Misc.bsa, Missing Thing.bsa\r\n\r\n[Launcher]\r\nbEnableFileSelection=1\r\n",
    );
    write(
        &p.join("SkyrimPrefs.ini"),
        "[Display]\r\nbSAOEnable=1\r\nfShadowDistance=8000\r\n\r\n[NavMesh]\r\nfA=1\r\n\r\n[Grass]\r\nb=1\r\n\r\n[NavMesh]\r\nfA=1\r\n",
    );
    write(&p.join("SkyrimCustom.ini"), "[Display]\r\nfDefaultWorldFOV=96.42\r\n[Papyrus]\r\nbEnableLogging=0\r\n");
    write(&f.game.join("Skyrim_Default.ini"), "[Display]\r\nfGamma=1.0\r\n[Papyrus]\r\nbEnableTrace=0\r\n");
    write(&f.game.join(r"Skyrim\SkyrimPrefs.ini"), "[Display]\r\nbSAOEnable=1\r\nfShadowDistance=3000\r\n");
    write(&f.game.join("High.ini"), "[Display]\r\nfShadowDistance=8000\r\nbSAOEnable=1\r\nfSAOIntensity=1.0\r\n");
    write(&f.data.join("Skyrim - Misc.bsa"), "not read");
    write(&f.data.join(r"SKSE\Plugins\GameSide.ini"), "[A]\r\nx=1\r\n");
    let m = &f.mods;
    // fSAOIntensity: a SkyrimPrefs key (High.ini) only the plugin INI sets, without a default.
    write(&m.join(r"Base Mod\BaseMod.ini"), "[Papyrus]\r\nbEnableLogging=1\r\n[Display]\r\nbSAOEnable=0\r\nfSAOIntensity=0.45\r\n");
    write(&m.join(r"Base Mod\SKSE\Plugins\Tweaks.ini"), "[Main]\r\niCount=1\r\n");
    write(&m.join(r"Patch Mod\SKSE\Plugins\Tweaks.ini"), "; Tweaks by someone\n[Main]\n; How many things\n; (1-10)\niCount = 5 ; inline\nbFlag=1");
    write(&m.join(r"Patch Mod\SKSE\Plugins\Huge.ini"), "x\n".repeat(doryx_insight::ini::MAX_LINES + 1));
    write(&m.join(r"Patch Mod\MCM\Settings\Patch.ini"), "[General]\nbOn=1\n");
    write(&m.join(r"Base Mod\Seeds_DISTR.ini"), "Keyword = X|NPC\r\n");
    write(&f.inst.join(r"overwrite\SKSE\Plugins\Over.ini"), "[A]\r\nx=1\r\n");
    f
}

fn rows(g: &IniFileGroups) -> Vec<&IniFileRow> {
    g.groups.iter().flat_map(|x| x.files.iter()).collect()
}

fn row<'a>(g: &'a IniFileGroups, id: &str) -> &'a IniFileRow {
    rows(g).into_iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id} not listed: {g:#?}"))
}

fn entry<'a>(d: &'a IniDocument, section: &str, key: &str) -> &'a IniEntry {
    d.entries
        .iter()
        .find(|e| e.section.eq_ignore_ascii_case(section) && e.key.eq_ignore_ascii_case(key))
        .unwrap_or_else(|| panic!("[{section}] {key} not in {}", d.file.name))
}

fn has(e: &IniEntry, kind: IniIssueKind) -> bool {
    e.issues.iter().any(|i| i.kind == kind)
}

fn set(section: &str, key: &str, value: &str) -> IniEdit {
    IniEdit::Set { section: section.into(), key: key.into(), value: value.into() }
}

const TWEAKS: &str = r"m|Patch Mod|SKSE\Plugins\Tweaks.ini";

fn ini_events(core: &Core) -> Vec<crate::api::TimelineEvent> {
    core.list_timeline(&TimelineQuery { limit: 50, before: None })
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == TimelineEventKind::Ini)
        .collect()
}

/// e2e 12 / 13: the list, the chain and the issues.
#[test]
fn ini_list_documents_and_chain() {
    let f = ini_instance("ini-list");
    let (core, _log) = open(&f);
    let g = core.list_ini_files().unwrap();
    assert!(g.local_settings);
    assert_eq!(g.groups[0].kind, IniGroupKind::Profile);
    assert_eq!(g.groups[0].title, "Профиль «Default» — свои INI (LocalSettings)");
    let ids: Vec<&str> = g.groups[0].files.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["p|Skyrim.ini", "p|SkyrimPrefs.ini", "p|SkyrimCustom.ini"]);
    assert!(g.groups[0].files.iter().all(|r| r.editable && r.scope == IniScope::Profile));
    assert!(row(&g, "p|Skyrim.ini").issues >= 3, "{:?}", row(&g, "p|Skyrim.ini"));
    // The plugin INI: read-only, in the chain.
    let plugin = row(&g, r"m|Base Mod|BaseMod.ini");
    assert_eq!((plugin.kind, plugin.editable), (IniFileKind::PluginIni, false));
    // SKSE: the winner is editable, the losing copy says who overrides it.
    let win = row(&g, TWEAKS);
    assert_eq!((win.kind, win.editable, win.overridden_by.as_deref()), (IniFileKind::Skse, true, None));
    assert_eq!((win.encoding, win.line_end, win.bom, win.keys), (IniEncoding::Ascii, IniLineEnd::Lf, false, 2));
    // Every INI of the game's own Data is read-only, said plainly.
    let game_side = row(&g, r"d|SKSE\Plugins\GameSide.ini");
    assert_eq!((game_side.editable, game_side.read_only_reason.as_deref()), (false, Some(crate::ini::files::GAME_DATA_READ_ONLY)));
    // More than a million lines: listed, read-only by its content, no keys.
    let huge = row(&g, r"m|Patch Mod|SKSE\Plugins\Huge.ini");
    assert_eq!((huge.editable, huge.keys, huge.line_end), (false, 0, IniLineEnd::Lf));
    assert_eq!(huge.read_only_reason.as_deref(), Some(doryx_insight::ini::ReadOnly::TooManyLines.text()));
    let lose = row(&g, r"m|Base Mod|SKSE\Plugins\Tweaks.ini");
    assert_eq!(lose.overridden_by.as_deref(), Some("Patch Mod"));
    assert!(!lose.editable && lose.read_only_reason.as_deref().unwrap().contains("перекрыт модом «Patch Mod»"));
    assert!(row(&g, r"m|Patch Mod|MCM\Settings\Patch.ini").editable);
    assert!(!row(&g, r"m|Base Mod|Seeds_DISTR.ini").editable);
    let over = row(&g, r"o|SKSE\Plugins\Over.ini");
    assert_eq!((over.scope, over.editable), (IniScope::Overwrite, true));
    let kinds: Vec<IniGroupKind> = g.groups.iter().map(|x| x.kind).collect();
    assert_eq!(
        kinds,
        [IniGroupKind::Profile, IniGroupKind::PluginIni, IniGroupKind::Skse, IniGroupKind::Mcm, IniGroupKind::Distributor]
    );
    // The contract shape.
    let v = serde_json::to_value(&g).unwrap();
    assert_eq!(v["groups"][1]["kind"], "plugin-ini");
    assert_eq!(v["groups"][0]["files"][0]["kind"], "game");
    assert_eq!(v["groups"][0]["files"][0]["lineEnd"], "crlf");
    assert_eq!(v["groups"][0]["files"][0]["encoding"], "ascii");
    assert!(v["groups"][0]["files"][0]["readOnlyReason"].is_null());
    // The enums keep the contract's strings.
    for (e, s) in [(IniEncoding::Ascii, "ascii"), (IniEncoding::Utf8, "utf-8"), (IniEncoding::Ansi, "ansi"), (IniEncoding::Utf16, "utf-16")] {
        assert_eq!(serde_json::to_value(e).unwrap(), s);
    }
    for (l, s) in [(IniLineEnd::Crlf, "crlf"), (IniLineEnd::Lf, "lf"), (IniLineEnd::Mixed, "mixed"), (IniLineEnd::None, "none")] {
        assert_eq!(serde_json::to_value(l).unwrap(), s);
    }

    // Skyrim.ini: SkyrimCustom.ini decides the FOV, BaseMod.ini the Papyrus log.
    let d = core.get_ini_file("p|Skyrim.ini").unwrap();
    assert_eq!(d.sha256, crate::ini::sha256_hex(&fs::read(f.profile.join("Skyrim.ini")).unwrap()));
    let fov = entry(&d, "Display", "fDefaultWorldFOV");
    let eff = fov.effective.as_ref().unwrap();
    assert_eq!((eff.value.as_str(), eff.decided_by.as_str()), ("96.42", "SkyrimCustom.ini профиля"));
    assert!(has(fov, IniIssueKind::CustomWins), "{:?}", fov.issues);
    let log = entry(&d, "Papyrus", "bEnableLogging");
    let eff = log.effective.as_ref().unwrap();
    assert_eq!((eff.value.as_str(), eff.decided_by.as_str()), ("1", "мод «Base Mod» (BaseMod.ini)"));
    assert!(has(log, IniIssueKind::PluginOverrides));
    assert!(
        log.issues.iter().any(|i| i.text == "Значение задаёт BaseMod.ini (мод «Base Mod»): в игре 1. Правка здесь ничего не изменит."),
        "{:?}",
        log.issues
    );
    assert_eq!(eff.chain.iter().filter(|l| l.wins).count(), 1);
    // The default of the game's file; a missing archive; a protected key.
    let gamma = entry(&d, "Display", "fGamma");
    assert_eq!(gamma.default.as_ref().map(|x| (x.value.as_str(), x.source.as_str())), Some(("1.0", "Skyrim_Default.ini")));
    assert_eq!(gamma.differs_from_default, Some(false));
    let list = entry(&d, "Archive", "sResourceArchiveList");
    assert!(list.issues.iter().any(|i| i.kind == IniIssueKind::MissingArchive && i.text.contains("Missing Thing.bsa")));
    assert!(!list.issues.iter().any(|i| i.text.contains("Skyrim - Misc.bsa")));
    assert!(entry(&d, "Launcher", "bEnableFileSelection").protected.is_some());
    assert!(d.text.as_deref().is_some_and(|t| t.contains("fGamma=1.0")));
    // SkyrimPrefs.ini: the repeated [NavMesh]; a Prefs key a plugin INI also sets (uncertain).
    let d = core.get_ini_file("p|SkyrimPrefs.ini").unwrap();
    let nav = entry(&d, "NavMesh", "fA");
    assert_eq!((nav.occurrences, nav.line), (2, 6));
    assert!(has(nav, IniIssueKind::Duplicate));
    assert!(d.sections.iter().any(|s| s.name == "NavMesh" && s.duplicate));
    let sao = entry(&d, "Display", "bSAOEnable");
    let eff = sao.effective.as_ref().unwrap();
    assert_eq!(eff.value, "1");
    assert!(eff.chain.iter().any(|l| l.uncertain && l.file == "BaseMod.ini" && !l.wins));
    assert!(eff.chain.iter().any(|l| l.wins && l.uncertain && l.file == "SkyrimPrefs.ini"), "wins only by STEP's rule: {eff:?}");
    assert_eq!(sao.issues.iter().filter(|i| i.kind == IniIssueKind::PrefsWins).count(), 1, "{:?}", sao.issues);
    assert_eq!(entry(&d, "Display", "fShadowDistance").default.as_ref().unwrap().value, "3000");
    // The plugin INI's own view.
    let d = core.get_ini_file(r"m|Base Mod|BaseMod.ini").unwrap();
    assert!(!d.file.editable);
    assert!(has(entry(&d, "Display", "bSAOEnable"), IniIssueKind::PrefsWins));
    assert_eq!(entry(&d, "Papyrus", "bEnableLogging").effective.as_ref().unwrap().value, "1");
    // A SkyrimPrefs key only the plugin INI sets, no default: the chain stays, uncertain.
    let sai = entry(&d, "Display", "fSAOIntensity");
    let eff = sai.effective.as_ref().expect("the chain is not lost");
    assert_eq!((eff.value.as_str(), eff.chain.len()), ("0.45", 1));
    assert!(eff.chain[0].wins && eff.chain[0].uncertain && eff.chain[0].file == "BaseMod.ini");
    assert!(has(sai, IniIssueKind::PrefsWins));
    // A mod INI: the author's comments, the inline comment.
    let d = core.get_ini_file(TWEAKS).unwrap();
    let c = entry(&d, "Main", "iCount");
    assert_eq!(c.value, "5");
    assert_eq!(c.inline_comment.as_deref(), Some("; inline"));
    assert_eq!(c.author_comment.as_deref(), Some("How many things\n(1-10)"));
    assert!(c.effective.is_none() && c.hint.is_none());
    // Search, preset, a bad id.
    let hits = core.search_ini("fgamma", &IniSearchOptions { kinds: None, limit: 10 }).unwrap();
    assert!(hits.iter().any(|h| h.file_id == "p|Skyrim.ini" && h.key == "fGamma"), "{hits:?}");
    let only_skse = core.search_ini("icount", &IniSearchOptions { kinds: Some(vec![IniFileKind::Skse]), limit: 10 }).unwrap();
    assert_eq!(only_skse.len(), 1, "the losing copy is not searched: {only_skse:?}");
    let p = core.compare_ini_preset(IniPreset::High).unwrap();
    let sd = p.rows.iter().find(|r| r.key == "fShadowDistance").unwrap();
    assert_eq!((sd.preset.as_str(), sd.current.as_deref(), sd.effective.as_deref()), ("8000", Some("8000"), Some("8000")));
    assert!(core.compare_ini_preset(IniPreset::Ultra).is_err());
    for bad in [r"m|Base Mod|..\..\x.ini", "p|other.ini", "zzz", r"m|Nope|a.ini", r"m|Base Mod|C:\a.ini"] {
        assert!(core.get_ini_file(bad).is_err(), "{bad}");
    }
    drop(core);
    cleanup(&f);
}

/// e2e 9: a profile INI edit writes only the changed bytes, is an `ini` event with a snapshot;
/// `undoIniEdit` and «Машина времени» bring the file back byte for byte; the plan says what has
/// no effect.
#[test]
fn ini_profile_edit_undo_and_restore() {
    // Writes refuse while any game process runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = ini_instance("ini-profile");
    let (core, _log) = open(&f);
    let path = f.profile.join("Skyrim.ini");
    let before = fs::read(&path).unwrap();
    let d = core.get_ini_file("p|Skyrim.ini").unwrap();
    // The plan: the FOV in Skyrim.ini has no effect (SkyrimCustom.ini decides).
    let plan = core.plan_ini_edits("p|Skyrim.ini", &d.sha256, &[set("Display", "fDefaultWorldFOV", "90")]).unwrap();
    assert_eq!(plan.blocked, None);
    assert_eq!(plan.undo, "снимок «Машины времени»");
    assert_eq!(plan.no_effect, ["fDefaultWorldFOV: не повлияет — в игре 96.42 из SkyrimCustom.ini профиля"]);
    assert_eq!(plan.changes[0].effective_after.as_deref(), Some("96.42"));
    assert!(!plan.changed_on_disk);
    // Decided by a plugin INI: said with the file and whose it is, no doubled brackets.
    let plan = core.plan_ini_edits("p|Skyrim.ini", &d.sha256, &[set("Papyrus", "bEnableLogging", "0")]).unwrap();
    assert_eq!(plan.no_effect, ["bEnableLogging: не повлияет — в игре 1 из BaseMod.ini мода «Base Mod»"]);
    assert_eq!(plan.changes[0].effective_after.as_deref(), Some("1"));
    // A SkyrimPrefs key a plugin INI also sets: it takes effect only by STEP's unverified rule.
    let prefs = core.get_ini_file("p|SkyrimPrefs.ini").unwrap();
    let plan = core.plan_ini_edits("p|SkyrimPrefs.ini", &prefs.sha256, &[set("Display", "bSAOEnable", "0")]).unwrap();
    assert!(plan.no_effect.is_empty(), "{plan:?}");
    assert!(
        plan.warnings.iter().any(|w| w.starts_with("bSAOEnable: BaseMod.ini мода «Base Mod» тоже задаёт этот ключ (0).") && w.contains("не проверял")),
        "{:?}",
        plan.warnings
    );
    // Protected keys and wrong types are refused in the plan and the save.
    let p = core.plan_ini_edits("p|Skyrim.ini", &d.sha256, &[set("Launcher", "bEnableFileSelection", "0")]).unwrap();
    assert!(p.blocked.as_deref().is_some_and(|b| b.contains("нужен для запуска")), "{p:?}");
    let e = core.save_ini_edits("p|Skyrim.ini", &d.sha256, &[set("Display", "fGamma", "bright")]).unwrap_err();
    assert!(e.0.contains("нужно число"), "{e}");
    assert!(core.save_ini_edits("p|Skyrim.ini", &d.sha256, &[IniEdit::Reset { section: "Display".into(), key: "fNoDefault".into() }]).is_err());

    // Save: only the value's bytes change.
    let saved = core.save_ini_edits("p|Skyrim.ini", &d.sha256, &[set("Display", "fGamma", "1.2")]).unwrap();
    let after = fs::read(&path).unwrap();
    assert_eq!(String::from_utf8(after.clone()).unwrap(), String::from_utf8(before.clone()).unwrap().replace("fGamma=1.0", "fGamma=1.2"));
    assert_eq!(entry(&saved, "Display", "fGamma").value, "1.2");
    assert_ne!(saved.sha256, d.sha256);
    let evs = ini_events(&core);
    assert_eq!(evs.len(), 1, "{evs:?}");
    assert_eq!(evs[0].title, "INI: Skyrim.ini — изменён 1 ключ");
    assert!(evs[0].detail.as_deref().is_some_and(|x| x.starts_with("fGamma: 1.0 → 1.2")), "{:?}", evs[0].detail);
    assert!(evs[0].snapshot_id.is_some());
    assert!(evs[0].file_edits.is_empty(), "profile INIs are in the snapshot, not in fileEdits");
    let saved_event = evs[0].id.clone();
    let saved_snapshot = evs[0].snapshot_id.clone().unwrap();
    // A reset to the game's default.
    let d2 = core.get_ini_file("p|Skyrim.ini").unwrap();
    core.save_ini_edits("p|Skyrim.ini", &d2.sha256, &[IniEdit::Reset { section: "Display".into(), key: "fGamma".into() }]).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before, "reset = the default value, every other byte the same");
    // Undo of the first save: the file no longer holds what it wrote.
    let e = core.undo_ini_edit(&saved_event, None).unwrap_err();
    assert!(e.0.starts_with("Файл менялся после этой правки"), "{e}");
    assert!(e.0.contains("fGamma: 1.2 → 1.0"), "{e}");
    // Undo of the reset (the newest): back to 1.2, byte for byte.
    let reset_event = ini_events(&core)[0].id.clone();
    let back = core.undo_ini_edit(&reset_event, Some("Skyrim.ini")).unwrap();
    assert_eq!(fs::read(&path).unwrap(), after);
    assert_eq!(entry(&back, "Display", "fGamma").value, "1.2");
    assert!(ini_events(&core)[0].title.contains("возвращено как было"));
    // Now the first save is undoable again: back to the start.
    core.undo_ini_edit(&saved_event, None).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    // «Машина времени»: the snapshot of the first save brings its INI back byte for byte.
    core.restore_snapshot(&saved_snapshot).unwrap();
    assert_eq!(fs::read(&path).unwrap(), after);
    drop(core);
    cleanup(&f);
}

/// e2e 10 / 11: a mod INI edit with blobs and undo; `INI_CHANGED` and the plan re-applied;
/// refusals of a losing copy, a hard link, a read-only file, due guard restores.
#[test]
fn ini_mod_edit_changed_file_and_refusals() {
    // Writes refuse while any game process runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = ini_instance("ini-mod");
    let (core, _log) = open(&f);
    let tweaks = f.mods.join(r"Patch Mod\SKSE\Plugins\Tweaks.ini");
    let before = fs::read(&tweaks).unwrap();
    let d = core.get_ini_file(TWEAKS).unwrap();
    let plan = core.plan_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "7")]).unwrap();
    assert_eq!((plan.blocked.as_deref(), plan.undo.as_str()), (None, "копия в истории DXMod"));
    let saved = core.save_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "7"), IniEdit::Add { section: "Main".into(), key: "bNew".into(), value: "0".into() }]).unwrap();
    assert_eq!(
        String::from_utf8(fs::read(&tweaks).unwrap()).unwrap(),
        "; Tweaks by someone\n[Main]\n; How many things\n; (1-10)\niCount = 7 ; inline\nbFlag=1\nbNew=0",
        "LF, the comment and the missing final newline kept"
    );
    assert_eq!(entry(&saved, "Main", "bNew").value, "0");
    let evs = ini_events(&core);
    assert_eq!(evs[0].title, "INI мода «Patch Mod»: Tweaks.ini — 2 ключа");
    assert_eq!(evs[0].file_edits.len(), 1);
    assert!(evs[0].file_edits[0].undoable && evs[0].file_edits[0].label == "Tweaks.ini мода «Patch Mod»");
    let v = serde_json::to_value(&evs[0]).unwrap();
    assert_eq!(v["kind"], "ini");
    assert_eq!(v["fileEdits"][0]["undoable"], true);
    // INI_CHANGED: the file changed after getIniFile (another editor).
    let d = core.get_ini_file(TWEAKS).unwrap();
    let theirs = String::from_utf8(fs::read(&tweaks).unwrap()).unwrap().replace("iCount = 7", "iCount = 9");
    fs::write(&tweaks, &theirs).unwrap();
    let e = core.save_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "3")]).unwrap_err();
    assert!(e.0.starts_with(crate::ini::write::INI_CHANGED), "{e}");
    assert_eq!(fs::read_to_string(&tweaks).unwrap(), theirs, "nothing written");
    let plan = core.plan_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "3"), set("Main", "bFlag", "0")]).unwrap();
    assert!(plan.changed_on_disk && plan.blocked.is_none());
    assert_eq!(plan.rebased.len(), 1, "only the key changed on both sides: {:?}", plan.rebased);
    assert_eq!((plan.rebased[0].theirs.as_str(), plan.rebased[0].yours.as_str()), ("9", "3"));
    assert_eq!(plan.changes[0].from.as_deref(), Some("9"));
    // Undo of the edit: the file changed since → refused, with what changed.
    let e = core.undo_ini_edit(&evs[0].id, None).unwrap_err();
    assert!(e.0.contains("[Main] iCount: 7 → 9"), "{e}");
    assert!(!ini_events(&core)[0].file_edits[0].undoable);
    // Put it back as DXMod wrote it: undo applies, byte for byte.
    fs::write(&tweaks, theirs.replace("iCount = 9", "iCount = 7")).unwrap();
    core.undo_ini_edit(&evs[0].id, Some(&tweaks.display().to_string())).unwrap();
    assert_eq!(fs::read(&tweaks).unwrap(), before);

    // Refusals.
    let lose = r"m|Base Mod|SKSE\Plugins\Tweaks.ini";
    let d = core.get_ini_file(lose).unwrap();
    let e = core.save_ini_edits(lose, &d.sha256, &[set("Main", "iCount", "2")]).unwrap_err();
    assert!(e.0.contains("перекрыт модом «Patch Mod»"), "{e}");
    let plugin = r"m|Base Mod|BaseMod.ini";
    let d = core.get_ini_file(plugin).unwrap();
    assert!(core.save_ini_edits(plugin, &d.sha256, &[set("Papyrus", "bEnableLogging", "0")]).is_err());
    // A hard link («Склад»), then a read-only file.
    let mcm = f.mods.join(r"Patch Mod\MCM\Settings\Patch.ini");
    let mcm_id = r"m|Patch Mod|MCM\Settings\Patch.ini";
    let link = f.base.join("linked.ini");
    fs::hard_link(&mcm, &link).unwrap();
    let d = core.get_ini_file(mcm_id).unwrap();
    assert!(!d.file.editable);
    let e = core.save_ini_edits(mcm_id, &d.sha256, &[set("General", "bOn", "0")]).unwrap_err();
    assert_eq!(e.0, crate::ini::files::LINKED);
    assert_eq!(fs::read_to_string(&mcm).unwrap(), "[General]\nbOn=1\n");
    fs::remove_file(&link).unwrap();
    doryx_dedup::fsops::set_attributes(&mcm, doryx_dedup::fsops::ATTR_READONLY).unwrap();
    let e = core.save_ini_edits(mcm_id, &d.sha256, &[set("General", "bOn", "0")]).unwrap_err();
    assert_eq!(e.0, crate::ini::files::READ_ONLY_ATTR);
    doryx_dedup::fsops::set_attributes(&mcm, 0).unwrap();
    // A due guard restore of a hunt / try-on refuses mod configs, not profile INIs.
    for (dir, what) in [(r"dxmod\hunt\guard", "охоты"), (r"dxmod\tryon\guard", "примерки")] {
        write(&f.inst.join(dir).join("manifest.json"), r#"{"files":[],"next":0,"pending":true}"#);
        let d = core.get_ini_file(mcm_id).unwrap();
        let e = core.save_ini_edits(mcm_id, &d.sha256, &[set("General", "bOn", "0")]).unwrap_err();
        assert!(e.0.starts_with(&format!("Идёт возврат файлов после {what}")), "{e}");
        let p = core.get_ini_file("p|SkyrimCustom.ini").unwrap();
        assert!(core.plan_ini_edits("p|SkyrimCustom.ini", &p.sha256, &[set("Display", "fGamma", "1.1")]).unwrap().blocked.is_none());
        fs::remove_dir_all(f.inst.join(dir)).unwrap();
    }
    // A DXMod task («Склад»), then a launch.
    lock(&core.dedup.st).busy = Some("applying");
    let d = core.get_ini_file(mcm_id).unwrap();
    assert!(core.save_ini_edits(mcm_id, &d.sha256, &[set("General", "bOn", "0")]).is_err());
    lock(&core.dedup.st).busy = None;
    assert!(core.events.try_begin_launch("тест"));
    let p = core.plan_ini_edits("p|Skyrim.ini", &core.get_ini_file("p|Skyrim.ini").unwrap().sha256, &[set("Display", "fGamma", "1.1")]).unwrap();
    assert!(p.blocked.as_deref().is_some_and(|b| b.contains("запущена игра или инструмент")), "{p:?}");
    core.events.set_game(crate::api::GameState::Idle);
    // The edit goes through afterwards.
    core.save_ini_edits(mcm_id, &d.sha256, &[set("General", "bOn", "0")]).unwrap();
    assert_eq!(fs::read_to_string(&mcm).unwrap(), "[General]\nbOn=0\n");
    drop(core);
    cleanup(&f);
}

/// The game and MO2 running refuse every INI write (each named).
#[test]
fn ini_refused_while_the_game_or_mo2_runs() {
    let _g = lock(&PROCESS_TESTS);
    let f = ini_instance("ini-procs");
    let (core, _log) = open(&f);
    let d = core.get_ini_file("p|Skyrim.ini").unwrap();
    for (exe, said) in [
        (f.inst.join("ModOrganizer.exe"), "Mod Organizer 2 запущен"),
        (f.base.join(r"other\SkyrimSE.exe"), "Игра запущена"),
    ] {
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::copy(probe_exe(), &exe).unwrap();
        let mut child = std::process::Command::new(&exe).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let e = core.save_ini_edits("p|Skyrim.ini", &d.sha256, &[set("Display", "fGamma", "1.1")]).unwrap_err();
        assert!(e.0.starts_with(said), "{}: {e}", exe.display());
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(&exe);
    }
    assert_eq!(core.get_ini_file("p|Skyrim.ini").unwrap().sha256, d.sha256, "nothing written");
    drop(core);
    cleanup(&f);
}

/// e2e 13: LocalSettings=false → the My Games INIs, shared by all profiles; their edit is undone
/// from the history (blobs); test profiles are never listed.
#[test]
fn ini_my_games_without_local_settings() {
    // Writes refuse while any game process runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = ini_instance("ini-mygames");
    write(&f.profile.join("settings.ini"), "[General]\r\nLocalSaves=false\r\nLocalSettings=false\r\n");
    write(&f.my_games.join("Skyrim.ini"), "[Display]\r\nfGamma=1.0\r\n");
    write(&f.my_games.join("SkyrimPrefs.ini"), "[Display]\r\nbSAOEnable=1\r\n");
    // Both DXMod test profiles exist, each with its own INIs.
    for p in crate::state::TEST_PROFILES {
        write(&f.inst.join("profiles").join(p).join("Skyrim.ini"), "[Display]\r\nfGamma=1.0\r\n");
    }
    assert_eq!(crate::state::TEST_PROFILES, [crate::hunt::TEST_PROFILE, crate::tryon::TRY_ON_PROFILE]);
    let (core, _log) = open(&f);
    let summary = core.get_instance().unwrap().unwrap();
    assert_eq!(summary.test_profiles, ["DXMod — Охотник", "DXMod — Примерочная"]);
    let g = core.list_ini_files().unwrap();
    assert!(!g.local_settings);
    assert_eq!(g.groups[0].title, "INI в «Документах» — общие для всех профилей без своих INI");
    let ids: Vec<&str> = g.groups[0].files.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["g|Skyrim.ini", "g|SkyrimPrefs.ini"]);
    for p in crate::state::TEST_PROFILES {
        assert!(rows(&g).iter().all(|r| !r.path.contains(p)), "{p}");
    }
    // Were a test profile the open one (`profile_on_open` never lets it be), every INI is
    // read-only — for the hunt's and for the try-on's alike (any spelling).
    let real = core.with_session(|s| Ok(s.profile.name.clone())).unwrap();
    for name in ["DXMod — Охотник", "dxmod — примерочная"] {
        assert!(crate::state::is_test_profile(name));
        core.with_session_mut(|s| {
            s.profile.name = name.into();
            Ok(())
        })
        .unwrap();
        let g = core.list_ini_files().unwrap();
        assert!(
            rows(&g).iter().all(|r| !r.editable && r.read_only_reason.as_deref() == Some("Открыт служебный профиль DXMod — его INI только для чтения.")),
            "{name}: {g:#?}"
        );
        let d = core.get_ini_file("g|Skyrim.ini").unwrap();
        let plan = core.plan_ini_edits("g|Skyrim.ini", &d.sha256, &[set("Display", "fGamma", "1.3")]).unwrap();
        assert!(plan.blocked.as_deref().is_some_and(|b| b.starts_with("Открыт служебный профиль")), "{name}: {plan:?}");
    }
    assert!(!crate::state::is_test_profile("Default"));
    core.with_session_mut(|s| {
        s.profile.name = real.clone();
        Ok(())
    })
    .unwrap();
    assert!(core.get_ini_file("p|Skyrim.ini").is_err(), "the profile's own INIs are not used");
    let d = core.get_ini_file("g|Skyrim.ini").unwrap();
    assert_eq!(d.file.scope, IniScope::MyGames);
    let plan = core.plan_ini_edits("g|Skyrim.ini", &d.sha256, &[set("Display", "fGamma", "1.3")]).unwrap();
    assert!(plan.warnings.iter().any(|w| w.contains("общие для всех профилей")));
    core.save_ini_edits("g|Skyrim.ini", &d.sha256, &[set("Display", "fGamma", "1.3")]).unwrap();
    assert_eq!(fs::read_to_string(f.my_games.join("Skyrim.ini")).unwrap(), "[Display]\r\nfGamma=1.3\r\n");
    let ev = ini_events(&core).remove(0);
    assert_eq!(ev.title, "INI в «Документах»: Skyrim.ini — 1 ключ");
    assert_eq!(ev.file_edits.len(), 1);
    core.undo_ini_edit(&ev.id, None).unwrap();
    assert_eq!(fs::read_to_string(f.my_games.join("Skyrim.ini")).unwrap(), "[Display]\r\nfGamma=1.0\r\n");
    drop(core);
    cleanup(&f);
}

/// The timeline keeps the INI edit events and their blobs through retention and GC.
#[test]
fn ini_edit_blobs_survive_retention_and_gc() {
    // Writes refuse while any game process runs: no fake game of another test meanwhile.
    let _g = lock(&PROCESS_TESTS);
    let f = ini_instance("ini-gc");
    let (core, _log) = open(&f);
    let d = core.get_ini_file(TWEAKS).unwrap();
    core.save_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "8")]).unwrap();
    let rec = core.timeline_events().into_iter().find(|e| !e.file_edits.is_empty()).unwrap();
    // Two events of the same old week: thinning keeps only the newer one — unless the older
    // holds an INI edit.
    let mut old = rec.clone();
    old.id = "old-edit".into();
    old.ms -= 200 * 24 * 60 * 60 * 1000;
    let mut later = old.clone();
    later.id = "old-later".into();
    later.ms += 60_000;
    later.file_edits.clear();
    let mut newest = rec.clone();
    newest.id = "newest".into();
    newest.file_edits.clear();
    let drop_of = |a: &crate::timeline::model::EventRec| {
        crate::timeline::retention::to_drop(&[a.clone(), later.clone(), newest.clone()], rec.ms + 1)
    };
    assert!(!drop_of(&old).contains("old-edit"));
    let mut plain = old.clone();
    plain.file_edits.clear();
    assert!(drop_of(&plain).contains("old-edit"), "the control: an old event without an edit is thinned out");
    let store = crate::timeline::store::Store::new(crate::timeline::timeline_dir(&doryx_core::Instance::open(&f.inst).unwrap()));
    let fe = &rec.file_edits[0];
    let st = store.gc_keeping(&[], &[fe.before.clone(), fe.after.clone()], Duration::ZERO).unwrap();
    assert!(st.kept >= 2);
    assert_eq!(store.get_blob(&fe.before).unwrap(), b"; Tweaks by someone\n[Main]\n; How many things\n; (1-10)\niCount = 5 ; inline\nbFlag=1");
    drop(core);
    cleanup(&f);
}

/// Makes «another program» save `text` into the file DXMod is writing, once, after DXMod's temp
/// file is on disk and before its last compare (the window of a profile backup and a flush).
fn their_save_during_the_write(text: &'static str) {
    crate::timeline::store::BEFORE_LAST_CHECK.with(|h| {
        *h.borrow_mut() = Some(Box::new(move |p: &Path| fs::write(p, text).unwrap()));
    });
}

/// Review 1: the last compare comes after the snapshot, the blobs and the temp file's flush,
/// right before the rename — a save by Notepad++ / BethINI in that window is never overwritten,
/// no event claims a write that did not happen, the «before» copy is what was really there, and
/// an undo is guarded the same way.
#[test]
fn ini_a_save_by_another_program_during_the_write_is_kept() {
    let _g = lock(&PROCESS_TESTS);
    let f = ini_instance("ini-race");
    let (core, _log) = open(&f);
    let tweaks = f.mods.join(r"Patch Mod\SKSE\Plugins\Tweaks.ini");
    // A mod INI.
    let d = core.get_ini_file(TWEAKS).unwrap();
    let theirs = "; Tweaks by someone\n[Main]\niCount = 9\n";
    their_save_during_the_write(theirs);
    let e = core.save_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "7")]).unwrap_err();
    assert!(e.0.starts_with(crate::ini::write::INI_CHANGED), "{e}");
    assert_eq!(fs::read_to_string(&tweaks).unwrap(), theirs, "their save stays");
    assert!(ini_events(&core).is_empty(), "no event of a write that did not happen");
    // Saved again on their version: the event's «before» copy is their file.
    let d = core.get_ini_file(TWEAKS).unwrap();
    core.save_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "7")]).unwrap();
    let rec = core.timeline_events().into_iter().find(|e| !e.file_edits.is_empty()).unwrap();
    let store = crate::timeline::store::Store::new(crate::timeline::timeline_dir(&doryx_core::Instance::open(&f.inst).unwrap()));
    assert_eq!(store.get_blob(&rec.file_edits[0].before).unwrap(), theirs.as_bytes());
    // The undo of that save: the file changes while DXMod puts it back.
    their_save_during_the_write("[Main]\niCount = 1\n");
    let e = core.undo_ini_edit(&rec.id, None).unwrap_err();
    assert!(e.0.starts_with("Файл изменился, пока DXMod его возвращал"), "{e}");
    assert_eq!(fs::read_to_string(&tweaks).unwrap(), "[Main]\niCount = 1\n");
    assert_eq!(ini_events(&core).len(), 1, "no undo event");
    // A profile INI: the profile backup (the snapshot) is made first, then the last compare.
    let path = f.profile.join("Skyrim.ini");
    let d = core.get_ini_file("p|Skyrim.ini").unwrap();
    their_save_during_the_write("[Display]\r\nfGamma=2.0\r\n");
    let e = core.save_ini_edits("p|Skyrim.ini", &d.sha256, &[set("Display", "fGamma", "1.2")]).unwrap_err();
    assert!(e.0.starts_with(crate::ini::write::INI_CHANGED), "{e}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "[Display]\r\nfGamma=2.0\r\n");
    assert_eq!(ini_events(&core).len(), 1, "no event of the refused profile save");
    drop(core);
    cleanup(&f);
}

/// Review 5: «Машина времени» off — a mod INI is refused (no copy anywhere), a profile INI is
/// saved with the plan saying it cannot be undone; and a write whose event fails gives the
/// owner a notice, not only a log line.
#[test]
fn ini_without_the_timeline_and_when_its_event_fails() {
    let _g = lock(&PROCESS_TESTS);
    let f = ini_instance("ini-no-timeline");
    let (core, _log) = open(&f);
    let tweaks = f.mods.join(r"Patch Mod\SKSE\Plugins\Tweaks.ini");
    let before = fs::read(&tweaks).unwrap();
    crate::timeline::OFF_ON_THIS_THREAD.with(|c| c.set(true));
    let d = core.get_ini_file(TWEAKS).unwrap();
    let plan = core.plan_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "7")]).unwrap();
    assert_eq!(plan.undo, "отменить будет нельзя (Машина времени выключена)");
    assert!(plan.blocked.as_deref().is_some_and(|b| b.starts_with("«Машина времени» выключена")), "{plan:?}");
    let e = core.save_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "7")]).unwrap_err();
    assert!(e.0.starts_with("«Машина времени» выключена"), "{e}");
    assert_eq!(fs::read(&tweaks).unwrap(), before, "not written");
    let p = core.get_ini_file("p|Skyrim.ini").unwrap();
    let plan = core.plan_ini_edits("p|Skyrim.ini", &p.sha256, &[set("Display", "fGamma", "1.2")]).unwrap();
    assert_eq!((plan.blocked.as_deref(), plan.undo.as_str()), (None, "отменить будет нельзя (Машина времени выключена)"));
    assert!(plan.warnings.iter().any(|w| w.contains("резервной копии профиля")), "{:?}", plan.warnings);
    core.save_ini_edits("p|Skyrim.ini", &p.sha256, &[set("Display", "fGamma", "1.2")]).unwrap();
    assert!(fs::read_to_string(f.profile.join("Skyrim.ini")).unwrap().contains("fGamma=1.2"));
    crate::timeline::OFF_ON_THIS_THREAD.with(|c| c.set(false));
    assert!(ini_events(&core).is_empty());
    assert!(core.events.tasks().iter().all(|t| t.id != "ini-notice"), "the plan said it: no notice");
    // The timeline is on, but its log cannot be written (a folder where the file should be).
    let log = crate::timeline::timeline_dir(&doryx_core::Instance::open(&f.inst).unwrap()).join("events.jsonl");
    let saved = fs::read(&log).ok();
    let _ = fs::remove_file(&log);
    fs::create_dir_all(&log).unwrap();
    let d = core.get_ini_file(TWEAKS).unwrap();
    core.save_ini_edits(TWEAKS, &d.sha256, &[set("Main", "iCount", "7")]).unwrap();
    assert!(fs::read_to_string(&tweaks).unwrap().contains("iCount = 7"), "the file is saved");
    let notice = core.events.tasks().into_iter().find(|t| t.id == "ini-notice").expect("a notice for the owner");
    assert_eq!(notice.outcome, Some(crate::api::TaskOutcome::Failed));
    assert!(
        notice.detail.as_deref().is_some_and(|d| d.starts_with("Tweaks.ini мода «Patch Mod»: файл сохранён, но «Машина времени» не записала событие")),
        "{notice:?}"
    );
    fs::remove_dir_all(&log).unwrap();
    if let Some(s) = saved {
        fs::write(&log, s).unwrap();
    }
    drop(core);
    cleanup(&f);
}

/// Review 1: DXMod's own INI writers — «Пульс Papyrus», the preflight INI fix, a launch adding
/// its missing keys — wait for the INI tab's write lock, so a tab save and they never
/// interleave.
#[test]
fn dxmod_ini_writers_wait_for_the_ini_write_lock() {
    let _g = lock(&PROCESS_TESTS);
    let f = fake_instance("ini-lock");
    let skyrim = f.profile.join("Skyrim.ini");
    let custom = f.profile.join("SkyrimCustom.ini");
    write(&skyrim, "[General]\r\nsLanguage=RUSSIAN\r\n[Archive]\r\nbInvalidateOlderFiles=1\r\n");
    write(&custom, "[Display]\r\nfGamma=1.0\r\n[Papyrus]\r\nbEnableLogging=0\r\n");
    let (core, log) = open(&f);
    let waits = |what: &str, run: Box<dyn FnOnce() + Send>, done: &dyn Fn() -> bool| {
        let held = lock(&core.ini.write);
        let t = std::thread::spawn(run);
        std::thread::sleep(Duration::from_millis(600));
        assert!(!done(), "{what}: wrote while the INI tab held the lock");
        assert!(!t.is_finished(), "{what}: did not wait");
        drop(held);
        t.join().unwrap();
        assert!(done(), "{what}: written after the lock");
    };
    let c = core.clone();
    let plan = crate::preflight::FixPlan::IniRemoveKeys {
        files: vec![skyrim.clone()],
        section: "Archive".into(),
        keys: vec!["bInvalidateOlderFiles".into()],
    };
    waits(
        "the preflight INI fix",
        Box::new(move || {
            c.apply_fixes(&[("INI".into(), plan)]).unwrap();
        }),
        &|| !fs::read_to_string(&skyrim).unwrap().contains("bInvalidateOlderFiles"),
    );
    let c = core.clone();
    waits(
        "«Пульс Papyrus»",
        Box::new(move || {
            c.set_papyrus_logging(true, None).unwrap();
        }),
        &|| fs::read_to_string(&custom).unwrap().contains("bEnableLogging=1"),
    );
    let c = core.clone();
    waits(
        "the launch",
        Box::new(move || {
            c.launch("Play").unwrap();
        }),
        &|| fs::read_to_string(&skyrim).unwrap().contains("bEnableFileSelection=1"),
    );
    wait_exited(&log, 1);
    drop(core);
    cleanup(&f);
}

/// Review 9: the preflight INI fix changes every file it can — one it cannot change (UTF-16,
/// read-only for the model) is named, the others are still fixed.
#[test]
fn preflight_ini_fix_keeps_going_past_a_file_it_cannot_change() {
    let f = fake_instance("ini-fix-many");
    let utf16 = |text: &str| {
        let mut v = vec![0xFF, 0xFE];
        for c in text.encode_utf16() {
            v.extend_from_slice(&c.to_le_bytes());
        }
        v
    };
    let locked = utf16("[Archive]\r\nbInvalidateOlderFiles=1\r\n");
    write(&f.profile.join("Skyrim.ini"), &locked);
    write(&f.profile.join("SkyrimCustom.ini"), "[Archive]\r\nbInvalidateOlderFiles=1\r\n");
    write(&f.profile.join("SkyrimPrefs.ini"), utf16("[Display]\r\nfGamma=1.0\r\n"));
    let (core, _log) = open(&f);
    let plan = crate::preflight::FixPlan::IniRemoveKeys {
        files: ["Skyrim.ini", "SkyrimPrefs.ini", "SkyrimCustom.ini"].iter().map(|n| f.profile.join(n)).collect(),
        section: "Archive".into(),
        keys: vec!["bInvalidateOlderFiles".into()],
    };
    let e = core.apply_fixes(&[("INI".into(), plan)]).unwrap_err();
    assert!(e.0.contains("файлов изменено: 1") && e.0.contains("UTF-16"), "{e}");
    assert_eq!(fs::read_to_string(f.profile.join("SkyrimCustom.ini")).unwrap(), "[Archive]\r\n", "fixed despite the first file");
    assert_eq!(fs::read(f.profile.join("Skyrim.ini")).unwrap(), locked, "untouched");
    drop(core);
    cleanup(&f);
}

// ------------------------------------------------------------------ the owner's build

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// SHA-256 of every file below `dir` (to prove nothing was written).
fn hash_tree(dir: &Path) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            } else if let Ok(data) = fs::read(&p) {
                out.insert(p.strip_prefix(dir).unwrap().display().to_string(), crate::ini::sha256_hex(&data));
            }
        }
    }
    out
}

/// Every `*.ini` below `dir` (names only).
fn inis_below(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let p = e.path();
            if t.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")) {
                out.push(p);
            }
        }
    }
}

/// One INI of the build as the model sees it: (path, bytes, round trip exact, encoding, line
/// ends, read-only reason, `meta.ini`, lines).
type Seen = (PathBuf, usize, bool, &'static str, &'static str, Option<&'static str>, bool, usize);

/// Read-only (`--ignored --nocapture`): `parse(x).serialize() == x` for every INI of the build
/// (all mods, Overwrite, the game folder, every profile), with the encodings, line ends and
/// read-only reasons the model sees; the profile folders hash the same before and after.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_every_ini_round_trips() {
    use doryx_insight::ini::IniDoc;
    use rayon::prelude::*;
    let inst = Path::new(INSTANCE);
    let profiles = inst.join("profiles");
    let before = hash_tree(&profiles);
    let t = Instant::now();
    let mut files = Vec::new();
    for d in [inst.join("mods"), inst.join("overwrite"), inst.join("Stock Game"), profiles.clone()] {
        inis_below(&d, &mut files);
    }
    let walk = ms(t);
    let t = Instant::now();
    let results: Vec<Seen> = files
        .par_iter()
        .filter_map(|p| {
            let data = fs::read(p).ok()?;
            let doc = IniDoc::parse(&data);
            let ok = doc.serialize() == data;
            let meta = p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("meta.ini"));
            let ro = doc.read_only.map(|r| match r {
                doryx_insight::ini::ReadOnly::Utf16 => "utf-16",
                doryx_insight::ini::ReadOnly::Nul => "nul",
                doryx_insight::ini::ReadOnly::TooBig => "too big",
                doryx_insight::ini::ReadOnly::OpenSection => "open section",
                doryx_insight::ini::ReadOnly::MixedEncoding => "mixed encoding",
                doryx_insight::ini::ReadOnly::LoneCr => "lone CR",
                doryx_insight::ini::ReadOnly::TooManyLines => "too many lines",
            });
            Some((p.clone(), data.len(), ok, doc.encoding.as_str(), doc.line_ends().as_str(), ro, meta, doc.lines.len()))
        })
        .collect();
    let parse = ms(t);
    let bad: Vec<&PathBuf> = results.iter().filter(|r| !r.2).map(|r| &r.0).collect();
    let count = |f: &dyn Fn(&Seen) -> bool| results.iter().filter(|r| f(r)).count();
    let longest = results.iter().max_by_key(|r| r.7);
    println!("most lines: {:?} (cap {})", longest.map(|r| (&r.0, r.7)), doryx_insight::ini::MAX_LINES);
    println!(
        "INI files {} ({} meta.ini, {} others), {:.1} MiB; walk {walk:.0} ms, parse + serialize {parse:.0} ms",
        results.len(),
        count(&|r| r.6),
        count(&|r| !r.6),
        results.iter().map(|r| r.1).sum::<usize>() as f64 / 1048576.0
    );
    for enc in ["ascii", "utf-8", "ansi", "utf-16"] {
        print!("{enc} {} · ", count(&|r| r.3 == enc));
    }
    println!();
    for le in ["crlf", "lf", "mixed", "none"] {
        print!("{le} {} · ", count(&|r| r.4 == le));
    }
    println!();
    for ro in ["utf-16", "nul", "too big", "open section", "mixed encoding", "lone CR", "too many lines"] {
        let n: Vec<&PathBuf> = results.iter().filter(|r| r.5 == Some(ro)).map(|r| &r.0).collect();
        println!("read-only {ro}: {} {:?}", n.len(), n.iter().take(5).collect::<Vec<_>>());
    }
    println!("round trip: {} of {} exact; failures {:?}", results.len() - bad.len(), results.len(), bad.iter().take(10).collect::<Vec<_>>());
    assert!(bad.is_empty());
    assert_eq!(hash_tree(&profiles), before, "nothing written");
}

/// Read-only (`--ignored --nocapture`): the INI tab on the owner's build — the list, the
/// documents of the three profile INIs, the chain of NO-LORE (design note §1.6–1.7: 20 values of
/// Skyrim.ini that SkyrimCustom.ini replaces, 48 plugin-INI values that differ from the
/// profile's, 13 of them SkyrimPrefs keys = uncertain), the exe names, timings; the profile
/// folder and `dxmod\` unchanged.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_ini_tab_and_chain() {
    let inst = Path::new(INSTANCE);
    let base = scratch("real-ini");
    let (sink, _log) = recorder();
    let core = Core::new(
        CoreOptions {
            paths: RuntimePaths { data_dir: base.join("dxmod-data"), usvfs_dir: PathBuf::new(), helper_exe: PathBuf::new() },
            user_dirs: None,
        },
        sink,
    );
    core.mark_ready();
    let t = Instant::now();
    let summary = core.open_instance(INSTANCE).unwrap();
    let profile_dir = inst.join("profiles").join(&summary.active_profile);
    let profile_before = hash_tree(&profile_dir);
    let dxmod_stamp = |p: &Path| {
        let mut v: Vec<(String, u64)> = Vec::new();
        let mut stack = vec![p.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let Ok(m) = e.metadata() else { continue };
                if m.is_dir() {
                    stack.push(e.path());
                } else {
                    v.push((e.path().display().to_string(), m.len()));
                }
            }
        }
        v.sort();
        v
    };
    let dxmod_before = dxmod_stamp(&inst.join("dxmod"));
    assert!(core.wait_background(Duration::from_secs(900)));
    println!("open + index: {:.0} ms (profile {})", ms(t), summary.active_profile);
    let ctx = core.ini_ctx().unwrap();
    let t = Instant::now();
    let g = crate::ini::chain::GameInis::load(&ctx);
    println!(
        "chain inputs: {} profile INIs, {} plugin INIs, {} default files, {} presets, {} SkyrimPrefs keys — {:.1} ms",
        g.files.len(),
        g.plugins.len(),
        g.defaults.len(),
        g.presets.len(),
        g.prefs_keys.len(),
        ms(t)
    );
    let t = Instant::now();
    let known = core.ini_known(&ctx, &g);
    println!("setting names from SkyrimSE.exe: {} ({:.0} ms incl. the scan)", known.from_exe, ms(t));
    let t = Instant::now();
    let _ = core.ini_known(&ctx, &g);
    println!("  cached: {:.2} ms", ms(t));
    let clashes = g.custom_clashes();
    println!("Skyrim.ini values SkyrimCustom.ini replaces: {}", clashes.len());
    for c in &clashes {
        println!("  [{}] {}: {} → {}", c.0, c.1, c.2, c.3);
    }
    let over = g.plugin_overrides();
    let uncertain = over.iter().filter(|o| o.5).count();
    let files: std::collections::BTreeSet<&str> = over.iter().map(|o| o.0.as_str()).collect();
    let keys: std::collections::BTreeSet<String> = over.iter().map(|o| format!("{}|{}", o.1.to_lowercase(), o.2.to_lowercase())).collect();
    println!(
        "plugin-INI values that differ from the profile's: {} ({} keys, {} files), uncertain (SkyrimPrefs keys): {uncertain}",
        over.len(),
        keys.len(),
        files.len()
    );
    for o in &over {
        println!("  {} [{}] {}: {} (profile {}){}", o.0, o.1, o.2, o.3, o.4, if o.5 { " — uncertain" } else { "" });
    }
    let t = Instant::now();
    let list = core.list_ini_files().unwrap();
    let cold = ms(t);
    let t = Instant::now();
    let list = core.list_ini_files().map(|_| list).unwrap();
    let warm = ms(t);
    let all = rows(&list);
    println!(
        "list: {} rows in {} groups, cold {cold:.0} ms, warm {warm:.0} ms; editable {}; overridden {}; rewritten by the game {}",
        all.len(),
        list.groups.len(),
        all.iter().filter(|r| r.editable).count(),
        all.iter().filter(|r| r.overridden_by.is_some()).count(),
        all.iter().filter(|r| r.rewritten_by_game).count()
    );
    for gr in &list.groups {
        println!("  {} · {}", gr.title, gr.files.len());
    }
    for id in ["p|Skyrim.ini", "p|SkyrimPrefs.ini", "p|SkyrimCustom.ini"] {
        let t = Instant::now();
        let d = core.get_ini_file(id).unwrap();
        let mut kinds: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for i in d.entries.iter().flat_map(|e| e.issues.iter()) {
            *kinds.entry(format!("{:?}", i.kind)).or_default() += 1;
        }
        println!(
            "{id}: {} keys, {} with an effective value, {} with a default, {} with a hint, issues {kinds:?} — {:.0} ms",
            d.entries.len(),
            d.entries.iter().filter(|e| e.effective.is_some()).count(),
            d.entries.iter().filter(|e| e.default.is_some()).count(),
            d.entries.iter().filter(|e| e.hint.is_some()).count(),
            ms(t)
        );
    }
    let t = Instant::now();
    let hits = core.search_ini("fGrass", &IniSearchOptions { kinds: None, limit: 1000 }).unwrap();
    println!("search «fGrass»: {} hits in {:.0} ms", hits.len(), ms(t));
    for p in [IniPreset::Low, IniPreset::Ultra] {
        let d = core.compare_ini_preset(p).unwrap();
        println!("{p:?}: {} keys, {} equal to the profile's", d.rows.len(), d.rows.iter().filter(|r| r.current.as_deref().is_some_and(|c| doryx_insight::ini::same_value(c, &r.preset))).count());
    }
    assert_eq!(hash_tree(&profile_dir), profile_before, "the profile folder is unchanged");
    assert_eq!(dxmod_stamp(&inst.join("dxmod")), dxmod_before, "dxmod is unchanged");
    if summary.active_profile == "V5.4 NO-LORE" {
        assert_eq!(clashes.len(), 20);
        assert_eq!((over.len(), uncertain), (48, 13));
    }
    drop(core);
    let _ = fs::remove_dir_all(&base);
}
