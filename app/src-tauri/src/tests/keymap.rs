//! «Карта клавиш» (design note §12, e2e 1–10): the game's controlmap winner (archive, a later
//! plugin's archive, loose, `ControlMap_Custom.txt`), MCM Helper (default only, user values in a
//! mod / Overwrite, a losing user file, `keybinds.json` shipped by a mod), schema files (decimal,
//! hex, VK list, names, a defaults copy, a losing copy, a disabled mod, `enabledBy`, JSON /
//! TOML read-only, sectionless), conflicts and game overlaps, rebinds through the INI writer with
//! their timeline events and undo, refusals, `INI_CHANGED`, TKL / missing keys, the «невидимые»
//! list from the preflight's script flags, «возможно» candidates, ignores, test profiles; plus
//! ignored read-only runs on the owner's build.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use doryx_insight::bsa::{TestEntry, write_test_bsa};
use doryx_insight::keymap_schema;

use super::*;
use crate::api::{TimelineEventKind, TimelineQuery};
use crate::keymap::EV_KEYMAP;
use crate::keymap::collect::{FORMAT_READ_ONLY, GAME_READ_ONLY, KEYBINDS_READ_ONLY, NO_MCM_FILE};
use crate::keymap::model::*;

const DATE: &str = "2026-11-19";

/// The game's controls (keyboard, mouse, gamepad columns).
fn controlmap(sprint: &str) -> String {
    format!(
        "// Header\r\n\r\n// Main Gameplay\r\nActivate\t0x12\t0xff\t0x1000\t1\t0\t1\t0x804\r\nSprint\t{sprint}\t0xff\t0x0100\t1\t0\t1\t0x8\r\n\
         Hotkey1\t0x02,0x4f\t0xff\t0xff\t1\t0\t0\t0x8\r\nWait\t0x14\t0xff\t0xff\t1\t0\t0\t0x8\r\n\
         Right Attack/Block\t0xff\t0x0\t0x0009\t1\t1\t1\t0x8\r\n\r\n// Menu Mode\r\nAccept\t!0,Activate\t0xff\t0x1000\t0\t0\t0\t0x8\r\n"
    )
}

fn bsa_with(entries: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let list: Vec<TestEntry<'_>> =
        entries.iter().map(|(folder, name, data)| TestEntry { folder, name, data, compressed: false }).collect();
    write_test_bsa(105, &list, false, true)
}

/// The test schema (every binding checked).
fn schema() -> keymap_schema::Schema {
    let json = format!(
        r#"{{ "version": 1, "files": [
      {{ "mod": "Risa", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\Risa.ini", "dll": null }},
         "copies": ["SKSE\\Plugins\\Risa.defaults.ini"],
         "bindings": [ {{ "id": "open", "title": "Открыть меню", "value": {{ "section": "General", "key": "HotkeyDIK", "codes": "dik" }},
            "modifiers": {{ "ctrl": {{ "section": "General", "key": "HotkeyCtrl", "codes": "flag" }} }},
            "unbound": ["0"], "trigger": "press", "contexts": ["gameplay"], "enabledBy": null, "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Menu Framework", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\Menu.ini" }},
         "bindings": [ {{ "id": "toggle", "title": "Меню", "value": {{ "section": "General", "key": "ToggleKey", "codes": "name" }},
            "unbound": [], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Tweaks", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\Tweaks.ini" }},
         "bindings": [ {{ "id": "osd", "title": "OSD", "value": {{ "section": "OSD", "key": "ToggleKey", "codes": "dik" }},
            "unbound": ["0x0"], "contexts": ["gameplay"], "enabledBy": {{ "section": "OSD", "key": "Enable", "equals": "true" }},
            "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Crash Logger", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\CrashLogger.ini" }},
         "bindings": [ {{ "id": "dump", "title": "Дамп потоков", "value": {{ "section": "Debug", "key": "Thread Dump Hotkey", "codes": "list", "items": "vk" }},
            "unbound": [], "contexts": ["global"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Unsearched Corpses Indicator", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\UnsearchedCorpsesIndicator.ini" }},
         "bindings": [ {{ "id": "toggle", "title": "Значки", "value": {{ "section": null, "key": "iToggleKey", "codes": "dik" }},
            "unbound": ["0"], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Clutter", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\Clutter.ini" }},
         "bindings": [ {{ "id": "settle", "title": "Вернуть предметы", "value": {{ "section": "Hotkey", "key": "Key", "codes": "dik" }},
            "unbound": ["0"], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "IED", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\IED.ini" }},
         "bindings": [ {{ "id": "ui", "title": "Окно IED", "value": {{ "section": "GUI", "key": "ToggleKeys", "codes": "combo", "items": "dik" }},
            "unbound": [], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Off", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\OffOnly.ini" }},
         "bindings": [ {{ "id": "k", "value": {{ "section": "A", "key": "Key", "codes": "dik" }}, "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Cam", "format": "json", "match": {{ "path": "SKSE\\Plugins\\Cam.json" }},
         "bindings": [ {{ "id": "swap", "title": "Плечо", "value": {{ "section": null, "key": "swapKey", "codes": "skse" }},
            "unbound": ["-1"], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Dodge", "format": "toml", "match": {{ "path": "SKSE\\Plugins\\dodge.toml" }},
         "bindings": [ {{ "id": "dodge", "title": "Уворот", "value": {{ "section": "Settings", "key": "uDodgeKey", "codes": "dik" }},
            "unbound": [], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "TestMcm", "format": "mcm-helper",
         "match": {{ "path": "MCM\\Config\\TestMcm\\config.json", "dll": null, "settings": "MCM\\Settings\\TestMcm.ini" }},
         "bindings": [ {{ "id": "close", "title": "Закрыть меню",
            "value": {{ "section": "General", "key": "iClose", "codes": "skse", "devices": ["keyboard", "mouse", "gamepad"] }},
            "unbound": ["-1"], "contexts": ["menu"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "SkyMenu", "format": "mcm-helper",
         "match": {{ "path": "MCM\\Config\\SkyMenu\\config.json", "dll": null, "settings": "MCM\\Settings\\SkyMenu_SE.ini" }},
         "bindings": [ {{ "id": "group-1", "title": "Группа 1",
            "value": {{ "section": "Controls", "key": "iGroup1", "codes": "skse", "devices": ["keyboard", "mouse", "gamepad"] }},
            "unbound": ["-1"], "contexts": ["favorites"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "Pad", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\Pad.ini" }},
         "bindings": [
           {{ "id": "act", "title": "Действие", "value": {{ "section": "Keys", "key": "Key", "codes": "dik", "devices": ["keyboard"] }},
              "also": [ {{ "section": "Keys", "key": "KeyName", "codes": "name", "devices": ["keyboard"], "unbound": ["NONE"] }} ],
              "gamepad": {{ "section": "Keys", "key": "PadKey", "codes": "skse", "devices": ["gamepad"] }},
              "unbound": ["0"], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }},
           {{ "id": "alt", "title": "Другое", "value": {{ "section": "Alt", "key": "Key", "codes": "dik" }},
              "also": [ {{ "section": "Alt", "key": "KeyName", "codes": "name" }} ],
              "unbound": ["0"], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }},
      {{ "mod": "PadAlso", "format": "ini", "match": {{ "path": "SKSE\\Plugins\\PadAlso.ini" }},
         "bindings": [
           {{ "id": "both", "title": "Оба поля", "value": {{ "section": "Both", "key": "Key", "codes": "skse", "devices": ["keyboard", "mouse", "gamepad"] }},
              "also": [ {{ "section": "Both", "key": "Key2", "codes": "skse", "devices": ["keyboard", "gamepad"], "unbound": ["-1"] }} ],
              "unbound": ["-1"], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }},
           {{ "id": "kb", "title": "Имя клавиши", "value": {{ "section": "Kb", "key": "Key", "codes": "skse", "devices": ["keyboard", "mouse", "gamepad"] }},
              "also": [ {{ "section": "Kb", "key": "KeyName", "codes": "name" }} ],
              "unbound": ["-1"], "contexts": ["gameplay"], "checked": {{ "on": "{DATE}" }} }} ] }}
    ] }}"#
    );
    let s = keymap_schema::parse(&json);
    assert!(s.error.is_none() && s.rejected.is_empty(), "{:?} {:#?}", s.error, s.rejected);
    s
}

/// The fake instance (`fake_instance`: mods ascending SKSE64, Base Mod, Off Mod (disabled),
/// Patch Mod (Patch.esp), Broken Mod (Broken.esp), Tools Mod) plus key files.
fn keymap_instance(name: &str) -> Fake {
    let f = fake_instance(name);
    let m = &f.mods;
    // The game's controls inside its interface archive (the default INI archive list).
    write(
        &f.data.join("Skyrim - Interface.bsa"),
        bsa_with(&[(r"interface\controls\pc", "controlmap.txt", controlmap("0x38").as_bytes())]),
    );
    // MCM Helper.
    write(
        &m.join(r"Patch Mod\MCM\Config\TestMcm\config.json"),
        r#"{ "modName": "TestMcm", "pages": [ { "pageDisplayName": "Keys", "content": [
          { "id": "iOpen:General", "type": "keymap", "text": "Открыть", "valueOptions": { "sourceType": "ModSettingInt" }, "ignoreConflicts": true },
          { "id": "iClose:General", "type": "keymap", "text": "$Close", "valueOptions": { "sourceType": "ModSettingInt" } },
          { "id": "iSaved", "type": "keymap", "text": "Сохранённая", "valueOptions": { "sourceType": "PropertyValueInt", "propertyName": "Key", "defaultValue": 48 } },
          { "id": "ToggleThing", "type": "keymap", "text": "Переключить" } ] } ] }"#,
    );
    write(&m.join(r"Patch Mod\MCM\Config\TestMcm\settings.ini"), "[General]\r\niOpen = 35\r\niClose = -1\r\n");
    write(&m.join(r"Tools Mod\MCM\Settings\TestMcm.ini"), "\u{feff}[General]\r\niOpen = 36\r\n");
    write(&m.join(r"Base Mod\MCM\Settings\TestMcm.ini"), "[General]\r\niOpen = 40\r\n");
    write(
        &m.join(r"Patch Mod\MCM\Config\OtherMcm\config.json"),
        r#"{ "modName": "OtherMcm", "content": [ { "id": "iKey:Main", "type": "keymap", "text": "$OtherKey", "valueOptions": { "sourceType": "ModSettingInt" } } ] }"#,
    );
    write(&f.inst.join(r"overwrite\MCM\Settings\OtherMcm.ini"), "[Main]\niKey=47\n");
    // Its menu texts: the Russian file (UTF-16 LE with a BOM, as the game reads them) wins over
    // the English one.
    write(&m.join(r"Patch Mod\Interface\Translations\OtherMcm_RUSSIAN.txt"), utf16le("$OtherMcm\tДругой мод\r\n$OtherKey\tДругая клавиша\r\n"));
    write(&m.join(r"Tools Mod\Interface\Translations\OtherMcm_ENGLISH.txt"), utf16le("$OtherKey\tOther key\r\n"));
    write(
        &m.join(r"Patch Mod\MCM\Config\DefaultOnly\config.json"),
        r#"{ "content": [ { "id": "iKey:Main", "type": "keymap", "text": "$NoSuchToken", "valueOptions": { "sourceType": "ModSettingInt" } } ] }"#,
    );
    // MCM Helper's own mod (its DLL) ships another mod's menu config: with a schema refinement
    // (SkyMenu) and without one (the config's modName).
    write(&m.join(r"Base Mod\SKSE\Plugins\MCMHelper.dll"), b"MZ");
    write(
        &m.join(r"Base Mod\MCM\Config\SkyMenu\config.json"),
        r#"{ "modName": "SkyMenu_SE", "content": [ { "id": "iGroup1:Controls", "type": "keymap", "text": "Группа", "valueOptions": { "sourceType": "ModSettingInt" } } ] }"#,
    );
    write(&m.join(r"Base Mod\MCM\Config\SkyMenu\settings.ini"), "[Controls]\r\niGroup1=67\r\n");
    write(
        &m.join(r"Base Mod\MCM\Config\PlainMenu\config.json"),
        r#"{ "modName": "PlainMenu_SE", "content": [ { "id": "iPlain:Main", "type": "keymap", "text": "Простая", "valueOptions": { "sourceType": "ModSettingInt" } } ] }"#,
    );
    write(&m.join(r"Base Mod\MCM\Config\PlainMenu\settings.ini"), "[Main]\r\niPlain=68\r\n");
    write(&m.join(r"Patch Mod\MCM\Config\DefaultOnly\settings.ini"), "[Main]\r\niKey=21\r\n");
    write(
        &m.join(r"Broken Mod\MCM\Settings\keybinds.json"),
        r#"{"version": 15, "keybinds": [{"keycode": 34, "modName": "TestMcm", "id": "ToggleThing"}, {"keycode": 49, "modName": "Ghost", "id": "x"}]}"#,
    );
    // SKSE plugins (schema).
    let p = m.join(r"Patch Mod\SKSE\Plugins");
    write(&p.join("Risa.ini"), "[General]\r\nHotkeyDIK=59\r\nHotkeyCtrl=0\r\n");
    write(&m.join(r"Base Mod\SKSE\Plugins\Risa.ini"), "[General]\r\nHotkeyDIK=60\r\n");
    write(&p.join("Risa.defaults.ini"), "[General]\r\nHotkeyDIK=14\r\n");
    write(&p.join("Menu.ini"), "[General]\r\nToggleKey = F1\r\n");
    write(&p.join("Tweaks.ini"), "[OSD]\r\nEnable = false\r\nToggleKey = 0xD2\r\n");
    write(&p.join("CrashLogger.ini"), "[Debug]\r\nThread Dump Hotkey = 17, 16, 123\r\n");
    write(&p.join("UnsearchedCorpsesIndicator.ini"), "; Toggle key (DX scan code)\niToggleKey = 38\nfScale = 1.0\n");
    write(&p.join("Clutter.ini"), "[Hotkey]\r\nKey = 79\r\n");
    write(&p.join("IED.ini"), "[GUI]\r\nToggleKeys=0x67\r\n");
    write(&p.join("Cam.json"), r#"{ "swapKey": 48 }"#);
    write(&p.join("dodge.toml"), "[Settings]\nuDodgeKey = 56 # LAlt\n");
    write(&p.join("Unknown.ini"), "[Hotkeys]\r\nPauseKey = 60\r\nCount = 5\r\n");
    write(&p.join("Pad.ini"), "[Keys]\r\nKey = 44\r\nKeyName = Z\r\nPadKey = 279\r\n[Alt]\r\nKey = 45\r\nKeyName = X\r\n");
    write(&p.join("PadAlso.ini"), "[Both]\r\nKey = 24\r\nKey2 = 24\r\n[Kb]\r\nKey = 25\r\nKeyName = P\r\n");
    write(&m.join(r"Off Mod\SKSE\Plugins\OffOnly.ini"), "[A]\r\nKey=30\r\n");
    f
}

/// UTF-16 LE with a BOM (the game's translation files).
fn utf16le(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn open_keymap(f: &Fake) -> (Arc<Core>, EventLog) {
    let (core, log) = open(f);
    core.set_keymap_schema(Some(schema()));
    assert!(core.wait_vdata(Duration::from_secs(60)));
    assert!(core.wait_keymap(Duration::from_secs(60)));
    (core, log)
}

/// The list changed on disk: a new index (and tree).
fn reindex(core: &Arc<Core>) {
    core.with_session_mut(|s| {
        s.generation += 1;
        Ok(())
    })
    .unwrap();
    core.request_rebuild();
    assert!(core.wait_background(Duration::from_secs(60)));
    assert!(core.wait_vdata(Duration::from_secs(60)));
}

fn binding<'a>(m: &'a KeyMap, id: &str) -> &'a KeyBinding {
    m.bindings.iter().chain(&m.possible).find(|b| b.id == id).unwrap_or_else(|| panic!("{id} not on the map: {:#?}", ids(m)))
}

fn ids(m: &KeyMap) -> Vec<&str> {
    m.bindings.iter().map(|b| b.id.as_str()).collect()
}

fn kc(code: u32, mods: &[KeyModifier]) -> KeyChord {
    let device = match code {
        1..=255 => KeyDevice::Keyboard,
        256..=265 => KeyDevice::Mouse,
        _ => KeyDevice::Gamepad,
    };
    KeyChord { device, code, mods: mods.to_vec() }
}

fn key_events(core: &Core) -> Vec<crate::api::TimelineEvent> {
    core.list_timeline(&TimelineQuery { limit: 50, before: None })
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == TimelineEventKind::Ini)
        .collect()
}

const RISA: &str = r"m|Patch Mod|SKSE\Plugins\Risa.ini|General|HotkeyDIK";
const MENU: &str = r"m|Patch Mod|SKSE\Plugins\Menu.ini|General|ToggleKey";
const TWEAKS: &str = r"m|Patch Mod|SKSE\Plugins\Tweaks.ini|OSD|ToggleKey";
const UCI: &str = r"m|Patch Mod|SKSE\Plugins\UnsearchedCorpsesIndicator.ini||iToggleKey";
const CLUTTER: &str = r"m|Patch Mod|SKSE\Plugins\Clutter.ini|Hotkey|Key";
const IED: &str = r"m|Patch Mod|SKSE\Plugins\IED.ini|GUI|ToggleKeys";
const OPEN: &str = r"m|Tools Mod|MCM\Settings\TestMcm.ini|General|iOpen";
const CLOSE: &str = r"m|Tools Mod|MCM\Settings\TestMcm.ini|General|iClose";
const PAD_ACT: &str = r"m|Patch Mod|SKSE\Plugins\Pad.ini|Keys|Key";
const PAD_ALT: &str = r"m|Patch Mod|SKSE\Plugins\Pad.ini|Alt|Key";
const PAD_BOTH: &str = r"m|Patch Mod|SKSE\Plugins\PadAlso.ini|Both|Key";
const PAD_KB: &str = r"m|Patch Mod|SKSE\Plugins\PadAlso.ini|Kb|Key";

/// e2e 1: the game's controls — an interface archive, a later plugin's archive, a loose copy,
/// `ControlMap_Custom.txt` in My Games — each wins in turn.
#[test]
fn keymap_game_controls_winner() {
    let f = keymap_instance("keymap-game");
    let (core, _log) = open_keymap(&f);
    let m = core.get_key_map().unwrap();
    assert_eq!((m.game.source.as_str(), m.game.custom), ("Skyrim - Interface.bsa", false), "{:?}", m.game);
    let sprint = binding(&m, "g|Main Gameplay|Sprint");
    assert_eq!(sprint.chords, vec![kc(0x38, &[]), kc(274, &[])]);
    assert_eq!((sprint.action.as_str(), sprint.owner.as_str(), sprint.contexts.clone()), ("Рывок", "Игра", vec!["gameplay".to_string()]));
    assert!(!sprint.editable && sprint.read_only_reason.as_deref() == Some(GAME_READ_ONLY));
    assert_eq!(binding(&m, "g|Main Gameplay|Hotkey1").chords, vec![kc(0x02, &[]), kc(0x4F, &[])]);
    assert_eq!(binding(&m, "g|Main Gameplay|Right Attack/Block").chords, vec![kc(256, &[]), kc(280, &[])]);
    assert_eq!(binding(&m, "g|Menu Mode|Accept").chords, vec![kc(0x12, &[]), kc(276, &[])], "!0,Activate");
    assert_eq!(binding(&m, "g|Menu Mode|Accept").contexts, vec!["menu".to_string()]);
    // A later plugin's archive (Patch.esp → Patch.bsa) overrides the INI-listed one.
    write(&f.mods.join(r"Patch Mod\Patch.bsa"), bsa_with(&[(r"interface\controls\pc", "controlmap.txt", controlmap("0x2a").as_bytes())]));
    reindex(&core);
    let m = core.get_key_map().unwrap();
    assert_eq!(m.game.source, "Patch.bsa");
    assert_eq!(binding(&m, "g|Main Gameplay|Sprint").chords[0], kc(0x2A, &[]));
    // A loose copy beats every archive.
    write(&f.mods.join(r"Base Mod\Interface\Controls\PC\controlmap.txt"), controlmap("0x39"));
    reindex(&core);
    let m = core.get_key_map().unwrap();
    assert_eq!(m.game.source, "Base Mod");
    assert_eq!(binding(&m, "g|Main Gameplay|Sprint").chords[0], kc(0x39, &[]));
    // The owner's own layout from the game's menu wins over all.
    write(&f.my_games.join("ControlMap_Custom.txt"), controlmap("0x1d"));
    let m = core.get_key_map().unwrap();
    assert_eq!((m.game.source.as_str(), m.game.custom), ("ControlMap_Custom.txt", true));
    let s = binding(&m, "g|Main Gameplay|Sprint");
    assert_eq!(s.chords[0], kc(0x1D, &[]));
    assert!(s.note.as_deref().is_some_and(|n| n.contains("ваша раскладка")));
    drop(core);
    cleanup(&f);
}

/// e2e 2, 3, 8: MCM Helper and schema files on the map; conflicts, game overlaps, missing and
/// numpad keys, free keys, the INI tab's `keyBindingId`, the preflight item, ignores,
/// «возможно» candidates.
#[test]
fn keymap_sources_conflicts_and_extras() {
    let f = keymap_instance("keymap-sources");
    let (core, _log) = open_keymap(&f);
    let m = core.get_key_map().unwrap();
    // MCM Helper: the winning user file (in a mod, with a BOM), a losing one, a default only,
    // a user file in Overwrite, a value from the config's settings.ini, keybinds.json.
    let open = binding(&m, OPEN);
    assert_eq!((open.source, open.reliability, open.raw.as_str()), (KeySource::McmHelper, KeyReliability::Exact, "36"));
    assert_eq!(open.chords, vec![kc(36, &[])]);
    assert!(open.editable && open.ignores_conflicts, "{open:?}");
    assert_eq!(open.overridden_copies, vec!["Base Mod".to_string()]);
    assert_eq!((open.action.as_str(), open.owner.as_str(), open.setting.as_str()), ("Открыть", "Patch Mod", "iOpen:General"));
    assert_eq!(open.file.as_ref().map(|f| (f.id.as_deref(), f.line)), Some((Some(r"m|Tools Mod|MCM\Settings\TestMcm.ini"), Some(2))));
    let close = binding(&m, CLOSE);
    assert!(close.chords.is_empty() && close.raw == "-1", "{close:?}");
    assert_eq!((close.action.as_str(), close.contexts.clone()), ("Закрыть меню", vec!["menu".to_string()]), "schema refinement");
    assert!(close.note.as_deref().is_some_and(|n| n.contains("стандартное значение мода")), "{close:?}");
    let other = binding(&m, r"m|Overwrite|MCM\Settings\OtherMcm.ini|Main|iKey");
    assert_eq!((other.chords.clone(), other.editable), (vec![kc(47, &[])], true));
    assert!(other.note.as_deref().is_some_and(|n| n.contains("Overwrite")));
    let dflt = m.bindings.iter().find(|b| b.setting == "iKey:Main" && b.raw == "21").unwrap();
    assert_eq!((dflt.editable, dflt.read_only_reason.as_deref()), (false, Some(NO_MCM_FILE)));
    // MCM Helper writes the user file only when a setting changes: the text says so.
    assert!(NO_MCM_FILE.contains("меняют настройку") && !NO_MCM_FILE.contains("откройте MCM"), "{NO_MCM_FILE}");
    // Menu texts through the mod's translation files (Russian first; review finding 10); a
    // token without a translation: the setting's name.
    assert_eq!(other.action, "Другая клавиша");
    assert_eq!(dflt.action, "iKey");
    // A menu config shipped inside MCM Helper's own mod belongs to the menu's mod: the schema's
    // refinement names it, else the config's modName.
    let sky = m.bindings.iter().find(|b| b.setting == "iGroup1:Controls").unwrap();
    assert_eq!(
        (sky.owner.as_str(), sky.action.as_str(), sky.chords.clone(), sky.contexts.clone()),
        ("SkyMenu (меню через MCM Helper)", "Группа 1", vec![kc(67, &[])], vec!["favorites".to_string()])
    );
    let plain = m.bindings.iter().find(|b| b.setting == "iPlain:Main").unwrap();
    assert_eq!((plain.owner.as_str(), plain.action.as_str()), ("PlainMenu_SE (меню через MCM Helper)", "Простая"));
    assert_eq!(plain.read_only_reason.as_deref(), Some(NO_MCM_FILE));
    let hot = binding(&m, "k|TestMcm|ToggleThing");
    assert_eq!((hot.source, hot.chords.clone(), hot.editable), (KeySource::McmKeybind, vec![kc(34, &[])], false));
    assert_eq!(hot.read_only_reason.as_deref(), Some(KEYBINDS_READ_ONLY));
    assert!(hot.note.as_deref().is_some_and(|n| n.contains("Broken Mod")), "{hot:?}");
    assert_eq!(binding(&m, "k|Ghost|x").chords, vec![kc(49, &[])]);
    // Saved in the save: an invisible entry with its default.
    let saved = m.invisible.iter().find(|i| i.kind == KeyInvisibleKind::SaveGlobal).unwrap();
    assert_eq!((saved.mod_name.as_str(), saved.defaults.len()), ("Patch Mod", 1));
    assert_eq!((saved.defaults[0].reliability, saved.defaults[0].chords.clone()), (KeyReliability::SaveDefault, vec![kc(48, &[])]));
    // Schema: decimal + flag, a name, hex with enabledBy, a VK list, sectionless, a combo.
    let risa = binding(&m, RISA);
    assert_eq!((risa.source, risa.reliability, risa.chords.clone()), (KeySource::SkseIni, KeyReliability::Schema, vec![kc(0x3B, &[])]));
    assert_eq!((risa.owner.as_str(), risa.mod_id.is_some(), risa.overridden_copies.clone()), ("Risa", true, vec!["Base Mod".to_string()]));
    assert!(risa.editable, "{risa:?}");
    assert_eq!(binding(&m, MENU).chords, vec![kc(0x3B, &[])]);
    let tw = binding(&m, TWEAKS);
    assert_eq!((tw.chords.clone(), tw.active), (vec![kc(0xD2, &[])], false));
    assert_eq!(tw.inactive_reason.as_deref(), Some("Клавиша выключена в настройках мода: [OSD] Enable = false."));
    let dump = binding(&m, r"m|Patch Mod|SKSE\Plugins\CrashLogger.ini|Debug|Thread Dump Hotkey");
    assert_eq!((dump.chords.clone(), dump.code_system), (vec![kc(0x58, &[KeyModifier::Ctrl, KeyModifier::Shift])], KeyCodeSystem::List));
    let uci = binding(&m, UCI);
    assert_eq!((uci.chords.clone(), uci.setting.as_str(), uci.editable), (vec![kc(38, &[])], "iToggleKey", true));
    assert_eq!(binding(&m, IED).chords, vec![kc(0x67, &[])]);
    // JSON / TOML: read-only in stage A.
    let cam = binding(&m, r"j|Patch Mod|SKSE\Plugins\Cam.json|swapKey");
    assert_eq!((cam.source, cam.chords.clone(), cam.editable), (KeySource::Json, vec![kc(48, &[])], false));
    assert_eq!(cam.read_only_reason.as_deref(), Some(FORMAT_READ_ONLY));
    let dodge = binding(&m, r"j|Patch Mod|SKSE\Plugins\dodge.toml|uDodgeKey");
    assert_eq!((dodge.source, dodge.chords.clone(), dodge.file.as_ref().and_then(|f| f.line)), (KeySource::Toml, vec![kc(0x38, &[])], Some(2)));
    // A defaults copy: dashed, never in conflicts; a disabled mod's file: not on the map.
    let copy = m.bindings.iter().find(|b| b.source == KeySource::Copy).unwrap();
    assert!(copy.file.as_ref().is_some_and(|f| f.rel_path.ends_with("Risa.defaults.ini")) && !copy.active && !copy.editable);
    assert!(m.bindings.iter().all(|b| !b.id.contains("OffOnly")));
    // Conflicts: F1 red (Risa + Menu), the game overlaps (Num1 ↔ Hotkey1, LAlt ↔ Sprint).
    let red: Vec<&KeyConflict> = m.conflicts.iter().filter(|c| c.severity == KeyConflictSeverity::Conflict).collect();
    assert_eq!(red.len(), 1, "{:#?}", m.conflicts);
    assert_eq!(red[0].bindings, vec![MENU.to_string(), RISA.to_string()]);
    assert_eq!((red[0].chord.clone(), red[0].contexts.clone()), (kc(0x3B, &[]), vec!["gameplay".to_string()]));
    let amber: Vec<&KeyConflict> = m.conflicts.iter().filter(|c| c.severity == KeyConflictSeverity::Overlap).collect();
    assert_eq!(amber.len(), 2, "{:#?}", m.conflicts);
    assert!(amber.iter().any(|c| c.bindings.contains(&CLUTTER.to_string()) && c.bindings.contains(&"g|Main Gameplay|Hotkey1".to_string())));
    assert!(amber.iter().any(|c| c.text.contains("«Рывок» (Sprint)")));
    assert!(m.conflicts.iter().all(|c| !c.bindings.iter().any(|b| b.contains("defaults"))));
    assert_eq!((m.stats.conflicts, m.stats.overlaps, m.stats.numpad), (1, 2, 1), "{:?}", m.stats);
    // Keys a keyboard does not have; free keys honour TKL.
    assert_eq!(m.missing_keys.len(), 1);
    assert_eq!((m.missing_keys[0].label.as_str(), m.missing_keys[0].bindings.clone()), ("F16", vec![IED.to_string()]));
    let tkl = core.suggest_free_keys(CLUTTER, &KeySuggestOptions { tkl: true, limit: 20 }).unwrap();
    assert!(!tkl.is_empty() && tkl.iter().all(|c| !doryx_insight::keys::is_numpad(c.code)), "{tkl:?}");
    let full = core.suggest_free_keys(CLUTTER, &KeySuggestOptions { tkl: false, limit: 2 }).unwrap();
    assert!(full.iter().all(|c| doryx_insight::keys::is_numpad(c.code)), "same block first: {full:?}");
    let near_f1 = core.suggest_free_keys(RISA, &KeySuggestOptions { tkl: false, limit: 3 }).unwrap();
    assert_eq!(near_f1, vec![kc(0x3C, &[]), kc(0x3D, &[]), kc(0x3E, &[])]);
    // «Возможно»: off the keyboard, never in conflicts.
    let pid = r"m|Patch Mod|SKSE\Plugins\Unknown.ini|Hotkeys|PauseKey";
    let pk = binding(&m, pid);
    assert!(m.possible.iter().any(|b| b.id == pid) && !m.bindings.iter().any(|b| b.id == pid));
    assert_eq!((pk.reliability, pk.chords.clone(), pk.editable), (KeyReliability::Possible, vec![kc(60, &[])], false));
    assert!(m.possible.iter().all(|b| !b.id.contains("Count")));
    // The INI tab knows the keys of the map.
    let d = core.get_ini_file(r"m|Patch Mod|SKSE\Plugins\Risa.ini").unwrap();
    for k in ["HotkeyDIK", "HotkeyCtrl"] {
        assert_eq!(d.entries.iter().find(|e| e.key == k).and_then(|e| e.key_binding_id.as_deref()), Some(RISA));
    }
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["entries"][0]["keyBindingId"], RISA);
    // The preflight item from the built map.
    let r = core.preflight_report().unwrap();
    let item = r.issues.iter().find(|i| i.id == crate::keymap::PREFLIGHT_ID).expect("keymap item");
    assert_eq!((item.title.as_str(), item.severity, item.category), ("Конфликты клавиш: 1", "info", "ini"));
    assert!(item.fix_label.is_none());
    assert!(item.detail.starts_with("Одна клавиша назначена сразу нескольким действиям (модам)"), "{}", item.detail);
    // «Это задумано»: hidden, counted out, back on request.
    let red_id = red[0].id.clone();
    core.set_key_conflict_ignored(&red_id, true).unwrap();
    let m2 = core.get_key_map().unwrap();
    assert!(m2.conflicts.iter().find(|c| c.id == red_id).unwrap().ignored);
    assert_eq!(m2.stats.conflicts, 0);
    assert!(fs::read_to_string(f.inst.join(r"dxmod\keymap.json")).unwrap().contains(&red_id));
    assert!(core.preflight_report().unwrap().issues.iter().all(|i| i.id != crate::keymap::PREFLIGHT_ID));
    core.set_key_conflict_ignored(&red_id, false).unwrap();
    assert_eq!(core.get_key_map().unwrap().stats.conflicts, 1);
    // A candidate confirmed as a DIK key: on the keyboard, amber at most, editable; then «не клавиша».
    let m3 = core.confirm_possible_key(pid, Some("dik")).unwrap();
    let pk = m3.bindings.iter().find(|b| b.id == pid).unwrap();
    assert_eq!((pk.reliability, pk.editable, pk.chords.clone()), (KeyReliability::Possible, true, vec![kc(60, &[])]));
    assert!(m3.possible.iter().all(|b| b.id != pid));
    let m4 = core.confirm_possible_key(pid, None).unwrap();
    assert!(m4.bindings.iter().chain(&m4.possible).all(|b| b.id != pid));
    assert!(core.confirm_possible_key("nope", Some("dik")).is_err());
    assert!(core.confirm_possible_key(pid, Some("morse")).is_err());
    let v = serde_json::to_value(&m4).unwrap();
    for k in ["generation", "profile", "game", "bindings", "possible", "conflicts", "invisible", "missingKeys", "stats", "building"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    assert_eq!(v["stats"]["invisibleMods"], m4.invisible.len());
    drop(core);
    cleanup(&f);
}

/// e2e 4, 5: rebinds through the INI writer — a decimal key, a modifier flag pair, a hex key, a
/// sectionless key (LF kept), unbinding, MCM Helper user files — each an `ini` event titled
/// «Клавиша …» that undoes byte for byte.
#[test]
fn keymap_rebinds_and_undo() {
    let _g = lock(&PROCESS_TESTS);
    let f = keymap_instance("keymap-rebind");
    let (core, log) = open_keymap(&f);
    let p = f.mods.join(r"Patch Mod\SKSE\Plugins");
    let risa_before = fs::read(p.join("Risa.ini")).unwrap();
    let m = core.get_key_map().unwrap();
    let red = m.conflicts.iter().find(|c| c.severity == KeyConflictSeverity::Conflict).unwrap().id.clone();
    let plan = core.plan_rebind(RISA, Some(&kc(0x40, &[]))).unwrap();
    assert_eq!((plan.from.as_str(), plan.to.as_str(), plan.blocked.as_deref()), ("F1", "F6", None), "{plan:?}");
    assert_eq!(plan.file_changes, vec![KeyFileChange { file: "Risa.ini".into(), line: Some(2), before: "59".into(), after: "64".into() }]);
    assert!(plan.new_conflicts.is_empty() && plan.resolved == vec![red.clone()], "{plan:?}");
    assert_eq!((plan.takes_effect.as_str(), plan.undo.as_str()), ("Вступит в силу при следующем запуске игры.", "копия в истории DXMod"));
    let sha = binding(&m, RISA).file.as_ref().unwrap().sha256.clone();
    let m2 = core.rebind_key(RISA, Some(&kc(0x40, &[])), &sha).unwrap();
    assert_eq!(fs::read_to_string(p.join("Risa.ini")).unwrap(), "[General]\r\nHotkeyDIK=64\r\nHotkeyCtrl=0\r\n");
    assert_eq!(binding(&m2, RISA).chords, vec![kc(0x40, &[])]);
    assert_eq!(m2.stats.conflicts, 0);
    let ev = key_events(&core);
    assert_eq!(ev[0].title, "Клавиша «Открыть меню» (Risa): F1 → F6");
    assert_eq!(ev[0].detail.as_deref(), Some("Risa.ini: [General] HotkeyDIK 59 → 64"));
    assert!(lock(&log).iter().any(|(n, _)| n == EV_KEYMAP));
    core.undo_ini_edit(&ev[0].id, None).unwrap();
    assert_eq!(fs::read(p.join("Risa.ini")).unwrap(), risa_before, "undo is byte-exact");
    // Ctrl + F7: the key and its modifier flag; Alt is not supported by this mod.
    let m = core.get_key_map().unwrap();
    let sha = binding(&m, RISA).file.as_ref().unwrap().sha256.clone();
    let plan = core.plan_rebind(RISA, Some(&kc(0x41, &[KeyModifier::Alt]))).unwrap();
    assert!(plan.blocked.as_deref().is_some_and(|b| b.contains("не поддерживает Alt")), "{plan:?}");
    let m2 = core.rebind_key(RISA, Some(&kc(0x41, &[KeyModifier::Ctrl])), &sha).unwrap();
    assert_eq!(fs::read_to_string(p.join("Risa.ini")).unwrap(), "[General]\r\nHotkeyDIK=65\r\nHotkeyCtrl=1\r\n");
    assert_eq!(binding(&m2, RISA).chords, vec![kc(0x41, &[KeyModifier::Ctrl])]);
    assert_eq!(key_events(&core)[0].title, "Клавиша «Открыть меню» (Risa): F1 → Ctrl+F7");
    // A hex key stays hex.
    let sha = binding(&m2, TWEAKS).file.as_ref().unwrap().sha256.clone();
    let m3 = core.rebind_key(TWEAKS, Some(&kc(0xC5, &[])), &sha).unwrap();
    assert_eq!(fs::read_to_string(p.join("Tweaks.ini")).unwrap(), "[OSD]\r\nEnable = false\r\nToggleKey = 0xC5\r\n");
    // Its two hex digits stay (review finding 1): Backspace is 0x0E, not 0xE.
    let plan = core.plan_rebind(TWEAKS, Some(&kc(0x0E, &[]))).unwrap();
    assert_eq!((plan.file_changes[0].before.as_str(), plan.file_changes[0].after.as_str()), ("0xC5", "0x0E"), "{plan:?}");
    // A key before any section: set in place, LF kept; then unbound with the schema's value.
    let sha = binding(&m3, UCI).file.as_ref().unwrap().sha256.clone();
    let m4 = core.rebind_key(UCI, Some(&kc(37, &[])), &sha).unwrap();
    assert_eq!(fs::read_to_string(p.join("UnsearchedCorpsesIndicator.ini")).unwrap(), "; Toggle key (DX scan code)\niToggleKey = 37\nfScale = 1.0\n");
    let uci_ev = key_events(&core)[0].clone();
    assert_eq!(uci_ev.title, "Клавиша «Значки» (Unsearched Corpses Indicator): L → K");
    let plan = core.plan_rebind(UCI, None).unwrap();
    assert_eq!((plan.to.as_str(), plan.file_changes[0].after.as_str()), ("не назначена", "0"));
    let sha = binding(&m4, UCI).file.as_ref().unwrap().sha256.clone();
    let m5 = core.rebind_key(UCI, None, &sha).unwrap();
    assert!(binding(&m5, UCI).chords.is_empty());
    assert_eq!(fs::read_to_string(p.join("UnsearchedCorpsesIndicator.ini")).unwrap(), "; Toggle key (DX scan code)\niToggleKey = 0\nfScale = 1.0\n");
    // No documented «no key»: unbinding is refused.
    let plan = core.plan_rebind(MENU, None).unwrap();
    assert!(plan.blocked.as_deref().is_some_and(|b| b.contains("снять клавишу нельзя")), "{plan:?}");
    // A name stays a name.
    let sha = binding(&m5, MENU).file.as_ref().unwrap().sha256.clone();
    core.rebind_key(MENU, Some(&kc(0xCF, &[])), &sha).unwrap();
    assert_eq!(fs::read_to_string(p.join("Menu.ini")).unwrap(), "[General]\r\nToggleKey = End\r\n");
    // MCM Helper: the winning user file inside a mod (BOM kept); a key only in the defaults is
    // added to its section; the plan names the MCM caveat.
    let tm = f.mods.join(r"Tools Mod\MCM\Settings\TestMcm.ini");
    let m = core.get_key_map().unwrap();
    let plan = core.plan_rebind(OPEN, Some(&kc(48, &[]))).unwrap();
    assert!(plan.takes_effect.contains("переназначьте её в MCM мода") && plan.blocked.is_none(), "{plan:?}");
    let sha = binding(&m, OPEN).file.as_ref().unwrap().sha256.clone();
    let m6 = core.rebind_key(OPEN, Some(&kc(48, &[])), &sha).unwrap();
    assert_eq!(fs::read_to_string(&tm).unwrap(), "\u{feff}[General]\r\niOpen = 48\r\n");
    assert_eq!(key_events(&core)[0].title, "Клавиша «Открыть» (Patch Mod): J → B");
    let sha = binding(&m6, CLOSE).file.as_ref().unwrap().sha256.clone();
    core.rebind_key(CLOSE, Some(&kc(30, &[])), &sha).unwrap();
    assert_eq!(fs::read_to_string(&tm).unwrap(), "\u{feff}[General]\r\niOpen = 48\r\niClose = 30\r\n");
    assert_eq!(fs::read_to_string(f.mods.join(r"Base Mod\MCM\Settings\TestMcm.ini")).unwrap(), "[General]\r\niOpen = 40\r\n", "the losing copy untouched");
    // The default-only MCM menu: no user file, read-only.
    let m = core.get_key_map().unwrap();
    let dflt = m.bindings.iter().find(|b| b.setting == "iKey:Main" && b.raw == "21").unwrap().clone();
    let e = core.rebind_key(&dflt.id, Some(&kc(22, &[])), "x").unwrap_err();
    assert_eq!(e.0, NO_MCM_FILE);
    // The sectionless edit undoes byte for byte too (the file changed since: refused first).
    let e = core.undo_ini_edit(&uci_ev.id, None).unwrap_err();
    assert!(e.0.contains("Файл менялся"), "{e}");
    // Devices (review finding 2): a keyboard-only field refuses a mouse or gamepad button; MCM
    // Helper takes all three; a pad button goes to the mod's gamepad field.
    let blocked = |id: &str, c: KeyChord| core.plan_rebind(id, Some(&c)).unwrap().blocked;
    assert_eq!(blocked(RISA, kc(258, &[])).as_deref(), Some("Мод «Risa» читает здесь только клавиатуру — кнопку мыши сюда назначить нельзя."));
    assert_eq!(blocked(RISA, kc(276, &[])).as_deref(), Some("Мод «Risa» читает здесь только клавиатуру — кнопку геймпада сюда назначить нельзя."));
    assert_eq!(blocked(PAD_ACT, kc(259, &[])).as_deref(), Some("Мод «Pad» читает здесь только клавиатуру — кнопку мыши сюда назначить нельзя."));
    assert_eq!(blocked(OPEN, kc(258, &[])), None);
    assert_eq!(blocked(OPEN, kc(276, &[])), None);
    let plan = core.plan_rebind(PAD_ACT, Some(&kc(278, &[]))).unwrap();
    assert_eq!(plan.file_changes, vec![KeyFileChange { file: "Pad.ini".into(), line: Some(4), before: "279".into(), after: "278".into() }]);
    // «Снять» unbinds the whole binding (findings 4, 5): the key, the other setting of the action
    // with its own «no key», the gamepad field with the binding's (same code system).
    let pad_ini = p.join("Pad.ini");
    let m = core.get_key_map().unwrap();
    assert_eq!(binding(&m, PAD_ACT).chords, vec![kc(44, &[]), kc(279, &[])]);
    let plan = core.plan_rebind(PAD_ACT, None).unwrap();
    assert_eq!(plan.blocked, None, "{plan:?}");
    let changes: Vec<(&str, &str)> = plan.file_changes.iter().map(|c| (c.before.as_str(), c.after.as_str())).collect();
    assert_eq!(changes, vec![("44", "0"), ("Z", "NONE"), ("279", "0")]);
    assert_eq!((plan.from.as_str(), plan.to.as_str()), ("Z, Геймпад: Y", "не назначена"));
    let sha = binding(&m, PAD_ACT).file.as_ref().unwrap().sha256.clone();
    let m7 = core.rebind_key(PAD_ACT, None, &sha).unwrap();
    assert_eq!(fs::read_to_string(&pad_ini).unwrap(), "[Keys]\r\nKey = 0\r\nKeyName = NONE\r\nPadKey = 0\r\n[Alt]\r\nKey = 45\r\nKeyName = X\r\n");
    assert!(binding(&m7, PAD_ACT).chords.is_empty(), "{:?}", binding(&m7, PAD_ACT));
    assert_eq!(key_events(&core)[0].title, "Клавиша «Действие» (Pad): Z, Геймпад: Y → не назначена");
    // An `also` setting without its own «no key» is never given the value's: refused, named.
    let before = fs::read(&pad_ini).unwrap();
    let plan = core.plan_rebind(PAD_ALT, None).unwrap();
    assert_eq!(
        plan.blocked.as_deref(),
        Some("DXMod не знает, какое значение у мода «Pad» значит «не назначена» ([Alt] KeyName) — снять клавишу нельзя.")
    );
    let sha = binding(&m7, PAD_ALT).file.as_ref().unwrap().sha256.clone();
    assert!(core.rebind_key(PAD_ALT, None, &sha).is_err());
    assert_eq!(fs::read(&pad_ini).unwrap(), before, "nothing written");
    drop(core);
    cleanup(&f);
}

/// Second review, finding 3: a gamepad button put into the value field of a mod without a
/// gamepad field writes the action's `also` setting too when that one reads the gamepad (the
/// schema's `devices`), so the old key does not keep working unseen; an `also` setting that reads
/// only the keyboard refuses the plan, naming the setting, and nothing is written.
#[test]
fn keymap_gamepad_into_value_with_also() {
    let _g = lock(&PROCESS_TESTS);
    let f = keymap_instance("keymap-pad-also");
    let (core, _log) = open_keymap(&f);
    let ini = f.mods.join(r"Patch Mod\SKSE\Plugins\PadAlso.ini");
    let m = core.get_key_map().unwrap();
    assert_eq!(binding(&m, PAD_BOTH).chords, vec![kc(24, &[])]);
    assert_eq!(binding(&m, PAD_KB).chords, vec![kc(25, &[])]);
    let pad = kc(276, &[]);
    // Both settings read the gamepad: both get the button.
    let plan = core.plan_rebind(PAD_BOTH, Some(&pad)).unwrap();
    assert_eq!(plan.blocked, None, "{plan:?}");
    let changes: Vec<(&str, &str)> = plan.file_changes.iter().map(|c| (c.before.as_str(), c.after.as_str())).collect();
    assert_eq!(changes, vec![("24", "276"), ("24", "276")]);
    let sha = binding(&m, PAD_BOTH).file.as_ref().unwrap().sha256.clone();
    let m2 = core.rebind_key(PAD_BOTH, Some(&pad), &sha).unwrap();
    assert_eq!(fs::read_to_string(&ini).unwrap(), "[Both]\r\nKey = 276\r\nKey2 = 276\r\n[Kb]\r\nKey = 25\r\nKeyName = P\r\n");
    assert_eq!(binding(&m2, PAD_BOTH).chords, vec![pad.clone()], "the map shows all the mod reads");
    // The other setting reads only the keyboard: refused, named, nothing written.
    let before = fs::read(&ini).unwrap();
    let plan = core.plan_rebind(PAD_KB, Some(&pad)).unwrap();
    assert_eq!(
        plan.blocked.as_deref(),
        Some("Мод «PadAlso» хранит эту клавишу ещё и в [Kb] KeyName, а там читает только клавиатуру — кнопку геймпада назначить нельзя.")
    );
    let sha = binding(&m2, PAD_KB).file.as_ref().unwrap().sha256.clone();
    assert!(core.rebind_key(PAD_KB, Some(&pad), &sha).is_err());
    assert_eq!(fs::read(&ini).unwrap(), before, "nothing written");
    // A keyboard key still goes into both settings.
    let plan = core.plan_rebind(PAD_KB, Some(&kc(31, &[]))).unwrap();
    let changes: Vec<(&str, &str)> = plan.file_changes.iter().map(|c| (c.before.as_str(), c.after.as_str())).collect();
    assert_eq!(changes, vec![("25", "31"), ("P", "S")], "{plan:?}");
    drop(core);
    cleanup(&f);
}

/// e2e 6, 7, 10: refusals — a game control, a save-held key, JSON, keybinds.json, a DXMod task,
/// a due guard restore, a hard link, a read-only file, the game and MO2 running; `INI_CHANGED`;
/// test profiles are never mapped.
#[test]
fn keymap_refusals_and_changed_files() {
    let _g = lock(&PROCESS_TESTS);
    let f = keymap_instance("keymap-refuse");
    let (core, _log) = open_keymap(&f);
    let risa = f.mods.join(r"Patch Mod\SKSE\Plugins\Risa.ini");
    let before = fs::read(&risa).unwrap();
    let m = core.get_key_map().unwrap();
    let sha = binding(&m, RISA).file.as_ref().unwrap().sha256.clone();
    let f6 = kc(0x40, &[]);
    for (id, text) in [
        ("g|Main Gameplay|Sprint", GAME_READ_ONLY),
        (r"j|Patch Mod|SKSE\Plugins\Cam.json|swapKey", FORMAT_READ_ONLY),
        ("k|TestMcm|ToggleThing", KEYBINDS_READ_ONLY),
    ] {
        let plan = core.plan_rebind(id, Some(&f6)).unwrap();
        assert_eq!(plan.blocked.as_deref(), Some(text), "{id}");
        assert_eq!(core.rebind_key(id, Some(&f6), "x").unwrap_err().0, text, "{id}");
    }
    let saved = m.invisible.iter().flat_map(|i| i.defaults.iter()).next().unwrap().id.clone();
    let plan = core.plan_rebind(&saved, Some(&f6)).unwrap();
    assert!(plan.blocked.as_deref().is_some_and(|b| b.contains("сохранении")), "{plan:?}");
    assert!(core.plan_rebind("m|nope", Some(&f6)).is_err());
    // A DXMod task: the map says so, the write refuses.
    assert!(core.events.try_begin_launch("тест"));
    let mm = core.get_key_map().unwrap();
    let r = binding(&mm, RISA);
    assert!(!r.editable && r.read_only_reason.as_deref().is_some_and(|x| x.contains("запущена игра или инструмент")), "{r:?}");
    assert!(core.rebind_key(RISA, Some(&f6), &sha).is_err());
    core.events.set_game(crate::api::GameState::Idle);
    // A due guard restore of a hunt.
    write(&f.inst.join(r"dxmod\hunt\guard\manifest.json"), r#"{"files":[],"next":0,"pending":true}"#);
    let e = core.rebind_key(RISA, Some(&f6), &sha).unwrap_err();
    assert!(e.0.starts_with("Идёт возврат файлов после охоты"), "{e}");
    fs::remove_dir_all(f.inst.join(r"dxmod\hunt")).unwrap();
    // A hard link («Склад»), a read-only file.
    let link = f.base.join("linked.ini");
    fs::hard_link(&risa, &link).unwrap();
    assert_eq!(core.rebind_key(RISA, Some(&f6), &sha).unwrap_err().0, crate::ini::files::LINKED);
    fs::remove_file(&link).unwrap();
    doryx_dedup::fsops::set_attributes(&risa, doryx_dedup::fsops::ATTR_READONLY).unwrap();
    assert_eq!(core.rebind_key(RISA, Some(&f6), &sha).unwrap_err().0, crate::ini::files::READ_ONLY_ATTR);
    doryx_dedup::fsops::set_attributes(&risa, 0).unwrap();
    // The game and MO2 running.
    for (exe, said) in [
        (f.inst.join("ModOrganizer.exe"), "Mod Organizer 2 запущен"),
        (f.base.join(r"other\SkyrimSE.exe"), "Игра запущена"),
    ] {
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::copy(probe_exe(), &exe).unwrap();
        let mut child = std::process::Command::new(&exe).args(["--sleep", "20000"]).current_dir(&f.base).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let e = core.rebind_key(RISA, Some(&f6), &sha).unwrap_err();
        assert!(e.0.starts_with(said), "{}: {e}", exe.display());
        let plan = core.plan_rebind(RISA, Some(&f6)).unwrap();
        assert!(plan.blocked.as_deref().is_some_and(|b| b.starts_with(said)), "{plan:?}");
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(&exe);
    }
    assert_eq!(fs::read(&risa).unwrap(), before, "nothing written");
    // INI_CHANGED: the file changed after the map was read.
    let theirs = "[General]\r\nHotkeyDIK=61\r\nHotkeyCtrl=0\r\n";
    fs::write(&risa, theirs).unwrap();
    let e = core.rebind_key(RISA, Some(&f6), &sha).unwrap_err();
    assert!(e.0.starts_with(crate::ini::write::INI_CHANGED), "{e}");
    assert_eq!(fs::read_to_string(&risa).unwrap(), theirs);
    let m = core.get_key_map().unwrap();
    assert_eq!(binding(&m, RISA).chords, vec![kc(61, &[])], "the map follows the file");
    // Test profiles are never mapped.
    let real = core.with_session(|s| Ok(s.profile.name.clone())).unwrap();
    for name in crate::state::TEST_PROFILES {
        core.with_session_mut(|s| {
            s.profile.name = name.into();
            Ok(())
        })
        .unwrap();
        let e = core.get_key_map().unwrap_err();
        assert!(e.0.contains("служебный профиль"), "{e}");
        assert!(core.set_key_conflict_ignored("abc", true).is_err());
    }
    core.with_session_mut(|s| {
        s.profile.name = real.clone();
        Ok(())
    })
    .unwrap();
    assert!(core.get_key_map().is_ok());
    drop(core);
    cleanup(&f);
}

/// e2e 9: the «невидимые» list from the preflight scan's script flags — a classic MCM script
/// that calls key options (loose, and inside a loaded archive), a script that calls
/// `RegisterForKey` without a menu, a classic script that loses to another copy; scripts that
/// only declare or define those functions (SKSE's `Form.pex`, an extender, SkyUI's
/// `SKI_ConfigBase`) list nobody (review finding 3); a member function calling its own mod's
/// Global helper that registers keys lists the mod, a library's helper called from another mod
/// does not list the library (second review, finding 2).
#[test]
fn keymap_invisible_mods_from_scripts() {
    use doryx_insight::pex::{MEMBER_NATIVE, PLAIN, write_minimal, write_with_calls};
    let f = keymap_instance("keymap-invisible");
    let classic = write_with_calls(
        "TestConfig",
        "SKI_ConfigBase",
        &[("OnPageReset", PLAIN, &["AddKeyMapOptionST"][..]), ("OnConfigInit", PLAIN, &[][..])],
        0,
    );
    write(&f.mods.join(r"Patch Mod\scripts\TestConfig.pex"), &classic);
    // The same path in a lower mod (loses): not listed for Base Mod.
    write(&f.mods.join(r"Base Mod\scripts\TestConfig.pex"), &classic);
    write(
        &f.mods.join(r"Tools Mod\scripts\KeyWatcher.pex"),
        write_with_calls("KeyWatcher", "Quest", &[("OnInit", PLAIN, &["RegisterForKey"][..]), ("OnKeyDown", PLAIN, &[][..])], 0),
    );
    // A classic menu only inside Broken Mod's archive (Broken.esp loads Broken.bsa; written below).
    let arch = write_with_calls("ArchConfig", "SKI_ConfigBase", &[("OnPageReset", PLAIN, &["AddKeyMapOption"][..])], 0);
    // Declarations and definitions only: SKSE's Form.pex declares the native, SkyUI's base
    // script defines the key options (and calls one of them itself), a script names a function
    // without calling it. None of these mods is listed.
    write(&f.mods.join(r"SKSE64\scripts\Form.pex"), write_minimal("Form", "", &[("RegisterForKey", MEMBER_NATIVE)], 0));
    // A library's Global helper registering the form its caller passes (Kris Papyrus Extender).
    write(
        &f.mods.join(r"SKSE64\scripts\PyramidUtils.pex"),
        write_with_calls("PyramidUtils", "", &[("RegisterForAllAlphaNumericKeys", 0x01, &["RegisterForKey"][..])], 0),
    );
    write(
        &f.mods.join(r"SKSE64\scripts\SKI_ConfigBase.pex"),
        write_with_calls(
            "SKI_ConfigBase",
            "Quest",
            &[("AddKeyMapOption", PLAIN, &[][..]), ("AddKeyMapOptionST", PLAIN, &["AddKeyMapOption"][..])],
            0,
        ),
    );
    write(
        &f.mods.join(r"SKSE64\scripts\Unused.pex"),
        write_minimal("Unused", "SKI_ConfigBase", &[("AddKeyMapOptionST", PLAIN), ("RegisterForKey", PLAIN)], 0),
    );
    // Second review, finding 2: a mod whose own member function calls its own Global helper that
    // calls RegisterForKey (Helper Mod: HelperQuest.OnInit → HelperUtil.RegisterKeys) is listed;
    // the library's helper (SKSE64's PyramidUtils) called only from another mod (Patch Mod) does
    // not list the library. The same pair inside a loaded archive (Broken Mod) is read again
    // from the archive.
    write(
        &f.mods.join(r"Helper Mod\scripts\HelperUtil.pex"),
        write_with_calls("HelperUtil", "", &[("RegisterKeys", 0x01, &["RegisterForKey"][..]), ("Unused", 0x01, &[][..])], 0),
    );
    write(
        &f.mods.join(r"Helper Mod\scripts\HelperQuest.pex"),
        write_with_calls("HelperQuest", "Quest", &[("OnInit", PLAIN, &["HelperUtil.RegisterKeys"][..]), ("OnKeyDown", PLAIN, &[][..])], 0),
    );
    // A script of the mod calling a same-named function of another class: not a caller.
    write(
        &f.mods.join(r"Helper Mod\scripts\OtherQuest.pex"),
        write_with_calls("OtherQuest", "Quest", &[("OnInit", PLAIN, &["OtherUtil.RegisterKeys"][..])], 0),
    );
    write(
        &f.mods.join(r"Patch Mod\scripts\UsesPyramid.pex"),
        write_with_calls("UsesPyramid", "Quest", &[("OnInit", PLAIN, &["PyramidUtils.RegisterForAllAlphaNumericKeys"][..])], 0),
    );
    let arch_util = write_with_calls("ArchUtil", "", &[("Bind", 0x01, &["RegisterForKey"][..])], 0);
    let arch_quest = write_with_calls("ArchQuest", "Quest", &[("OnInit", PLAIN, &["ArchUtil.Bind"][..])], 0);
    write(
        &f.mods.join(r"Broken Mod\Broken.bsa"),
        bsa_with(&[("scripts", "archconfig.pex", &arch), ("scripts", "archutil.pex", &arch_util), ("scripts", "archquest.pex", &arch_quest)]),
    );
    let modlist = fs::read_to_string(f.profile.join("modlist.txt")).unwrap();
    write(&f.profile.join("modlist.txt"), modlist.replacen("+Tools Mod\r\n", "+Helper Mod\r\n+Tools Mod\r\n", 1));
    let (core, _log) = open_keymap(&f);
    let m = core.get_key_map().unwrap();
    assert!(m.invisible.iter().all(|i| i.kind == KeyInvisibleKind::SaveGlobal), "no scan yet: {:#?}", m.invisible);
    core.run_preflight_scan().unwrap();
    assert!(core.wait_keymap(Duration::from_secs(60)));
    let m = core.get_key_map().unwrap();
    let kinds: Vec<(&str, KeyInvisibleKind)> = m.invisible.iter().map(|i| (i.mod_name.as_str(), i.kind)).collect();
    assert!(kinds.contains(&("Patch Mod", KeyInvisibleKind::ClassicMcm)), "{kinds:?}");
    assert!(kinds.contains(&("Broken Mod", KeyInvisibleKind::ClassicMcm)), "archived: {kinds:?}");
    assert!(kinds.contains(&("Tools Mod", KeyInvisibleKind::Papyrus)), "{kinds:?}");
    assert!(kinds.contains(&("Helper Mod", KeyInvisibleKind::Papyrus)), "own Global helper: {kinds:?}");
    assert!(!kinds.iter().any(|(n, _)| *n == "Base Mod"), "a losing copy: {kinds:?}");
    assert!(!kinds.iter().any(|(n, _)| *n == "SKSE64"), "declarations, a library's helper: {kinds:?}");
    assert_eq!(kinds.iter().filter(|(_, k)| *k != KeyInvisibleKind::SaveGlobal).count(), 4, "{kinds:?}");
    // The flags themselves: the caller (not the helper), loose and archived; nothing for the
    // library or for the caller of the library's helper.
    let inst = core.ini_ctx().unwrap().inst.dir.clone();
    let flags = crate::preflight::scan::keymap_script_flags(&core, &core.paths.data_dir, &inst).unwrap();
    let of = |name: &str| -> Vec<(String, u8)> {
        flags.iter().find(|(k, _)| k.ends_with(&format!("\\{}", name.to_lowercase()))).map(|(_, v)| v.clone()).unwrap_or_default()
    };
    let reg = doryx_insight::keymap::SCRIPT_REGISTER_FOR_KEY;
    assert_eq!(of("Helper Mod"), vec![(r"scripts\helperquest.pex".to_string(), reg)]);
    assert!(of("Broken Mod").contains(&(r"scripts\archquest.pex".to_string(), reg)), "{:?}", of("Broken Mod"));
    assert!(!of("Broken Mod").iter().any(|(p, _)| p.contains("archutil")), "{:?}", of("Broken Mod"));
    assert!(of("SKSE64").is_empty(), "{:?}", of("SKSE64"));
    assert!(!of("Patch Mod").iter().any(|(p, _)| p.contains("usespyramid")), "{:?}", of("Patch Mod"));
    let pm = m.invisible.iter().find(|i| i.kind == KeyInvisibleKind::ClassicMcm && i.mod_name == "Patch Mod").unwrap();
    assert!(pm.text.contains("MCM → Patch Mod") && pm.mod_id.is_some(), "{pm:?}");
    assert_eq!(m.stats.invisible_mods as usize, m.invisible.len());
    drop(core);
    cleanup(&f);
}

// ------------------------------------------------------------------ the owner's build

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// SHA-256 of every file below `dir`.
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

/// (path, size) of every file below `dir` (DXMod's own folder: nothing added or changed).
fn stamp_tree(dir: &Path) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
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
}

fn report(m: &KeyMap, label: &str) {
    let mods: Vec<&KeyBinding> = m.bindings.iter().filter(|b| b.source != KeySource::Game && b.source != KeySource::Copy).collect();
    let by_source = |s: KeySource| m.bindings.iter().filter(|b| b.source == s).count();
    println!(
        "[{label}] game «{}» (custom {}): {} game bindings; mod bindings {} ({} with a key; keyboard/mouse {}), owners {}; \
         MCM Helper {} / keybinds {} / SKSE INI {} / JSON {} / TOML {} / copies {}; possible {}",
        m.game.source,
        m.game.custom,
        by_source(KeySource::Game),
        mods.len(),
        m.stats.bindings,
        mods.iter().filter(|b| b.chords.iter().any(|c| c.device != KeyDevice::Gamepad)).count(),
        m.stats.mods,
        by_source(KeySource::McmHelper),
        by_source(KeySource::McmKeybind),
        by_source(KeySource::SkseIni),
        by_source(KeySource::Json),
        by_source(KeySource::Toml),
        by_source(KeySource::Copy),
        m.possible.len()
    );
    let label_of = |c: &KeyChord| c.to_chord().map(|x| x.label()).unwrap_or_default();
    for c in &m.conflicts {
        if c.severity == KeyConflictSeverity::Info {
            continue;
        }
        let who: Vec<String> = c
            .bindings
            .iter()
            .map(|id| m.bindings.iter().find(|b| &b.id == id).map_or(id.clone(), |b| format!("{} ({})", b.action, b.owner)))
            .collect();
        println!("  {:?} {} {:?}: {}", c.severity, label_of(&c.chord), c.contexts, who.join(" | "));
    }
    println!(
        "  stats {:?}; missing keys {:?}; invisible: {} classic MCM, {} papyrus, {} save-held MCM Helper",
        m.stats,
        m.missing_keys.iter().map(|k| (k.label.clone(), k.bindings.len())).collect::<Vec<_>>(),
        m.invisible.iter().filter(|i| i.kind == KeyInvisibleKind::ClassicMcm).count(),
        m.invisible.iter().filter(|i| i.kind == KeyInvisibleKind::Papyrus).count(),
        m.invisible.iter().filter(|i| i.kind == KeyInvisibleKind::SaveGlobal).count()
    );
}

/// Read-only (`--ignored --nocapture`): the key map of the owner's build — the controlmap
/// winner and its events / contexts, MCM Helper mods and controls, conflicts and game overlaps,
/// the «невидимые» mods (after a preflight scan into a scratch cache), timings; then the same
/// with the schema read as if checked (what the fact-check would give). The profile folder, every
/// key file and `dxmod\` are the same before and after.
#[test]
#[ignore = "reads the live TrueAE instance; run explicitly with --ignored"]
fn real_build_key_map() {
    let inst = Path::new(INSTANCE);
    let base = scratch("real-keymap");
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
    let dxmod_before = stamp_tree(&inst.join("dxmod"));
    assert!(core.wait_background(Duration::from_secs(900)));
    assert!(core.wait_vdata(Duration::from_secs(900)));
    println!("open + index + vdata: {:.0} ms (profile {})", ms(t), summary.active_profile);
    let t = Instant::now();
    let m = core.get_key_map().unwrap();
    let cold = ms(t);
    *lock(&core.keymap.built) = None;
    let t = Instant::now();
    let _ = core.get_key_map().unwrap();
    let rebuilt = ms(t);
    let t = Instant::now();
    let _ = core.get_key_map().unwrap();
    let warm = ms(t);
    println!("key map: first {cold:.0} ms, rebuilt with warm files {rebuilt:.0} ms, cached {warm:.1} ms");
    let phases = |label: &str| {
        if let Some(b) = lock(&core.keymap.built).clone() {
            let p: Vec<String> = b.timings.iter().map(|(n, ms)| format!("{n} {ms:.0}")).collect();
            println!("  build phases ({label}), ms: {}", p.join(" · "));
        }
    };
    phases("warm rebuild");
    if let Some(b) = lock(&core.keymap.built).clone() {
        println!("controlmap parsed: {} contexts, {} events", b.game_parse.0, b.game_parse.1);
    }
    let first_files: std::collections::BTreeSet<String> = m.bindings.iter().filter_map(|b| b.file.as_ref()).map(|f| f.path.clone()).collect();
    let first_before: Vec<(String, String)> =
        first_files.iter().filter_map(|p| fs::read(p).ok().map(|d| (p.clone(), crate::ini::sha256_hex(&d)))).collect();
    // The controlmap census.
    let ctx = core.ini_ctx().unwrap();
    let path = std::path::PathBuf::from(&m.bindings.iter().find(|b| b.source == KeySource::Game).unwrap().file.as_ref().unwrap().path);
    println!("controlmap winner: «{}» ({})", m.game.source, path.display());
    let game_bindings = m.bindings.iter().filter(|b| b.source == KeySource::Game).count();
    let contexts: std::collections::BTreeSet<String> =
        m.bindings.iter().filter(|b| b.source == KeySource::Game).map(|b| b.id.split('|').nth(1).unwrap_or("").to_string()).collect();
    println!("game: {game_bindings} bound events in {} contexts with a bound event", contexts.len());
    let mcm: std::collections::BTreeSet<&str> = m.bindings.iter().filter(|b| b.source == KeySource::McmHelper).map(|b| b.owner.as_str()).collect();
    println!(
        "MCM Helper: {} mods, {} ModSettingInt controls ({} with a key, {} editable, {} without a user file), {} keybind hotkeys",
        mcm.len(),
        m.bindings.iter().filter(|b| b.source == KeySource::McmHelper).count(),
        m.bindings.iter().filter(|b| b.source == KeySource::McmHelper && !b.chords.is_empty()).count(),
        m.bindings.iter().filter(|b| b.source == KeySource::McmHelper && b.editable).count(),
        m.bindings.iter().filter(|b| b.read_only_reason.as_deref() == Some(NO_MCM_FILE)).count(),
        m.bindings.iter().filter(|b| b.source == KeySource::McmKeybind).count(),
    );
    // Menu texts: MCM Helper bindings whose action is still the setting's name (no text, no
    // translation), and the owners of menus shipped inside MCM Helper's own mod.
    let mcm_rows: Vec<&KeyBinding> = m.bindings.iter().filter(|b| matches!(b.source, KeySource::McmHelper | KeySource::McmKeybind)).collect();
    let raw_names: Vec<String> = mcm_rows
        .iter()
        .filter(|b| b.setting.split(':').next().is_some_and(|k| k.eq_ignore_ascii_case(&b.action)) || b.action == b.setting)
        .map(|b| format!("{} {}", b.owner, b.action))
        .collect();
    let via: std::collections::BTreeSet<&str> =
        mcm_rows.iter().filter(|b| b.owner.ends_with("(меню через MCM Helper)")).map(|b| b.owner.as_str()).collect();
    println!("MCM Helper titles still a setting name: {} of {} {:?}; menus via MCM Helper: {via:?}", raw_names.len(), mcm_rows.len(), raw_names);
    report(&m, "embedded schema");
    // The «невидимые» need the preflight scan (into the scratch data folder).
    let t = Instant::now();
    let stats = core.run_preflight_scan().unwrap();
    println!("preflight scan: {:.0} ms ({} pex, {} archive scripts read)", ms(t), stats.pex, stats.archive_scripts_read);
    assert!(core.wait_keymap(Duration::from_secs(120)));
    let t = Instant::now();
    let m = core.get_key_map().unwrap();
    println!("key map after the scan: {:.0} ms", ms(t));
    report(&m, "embedded schema + scan");
    for i in &m.invisible {
        println!("  invisible {:?}: {}", i.kind, i.mod_name);
    }
    // The schema as if every binding were checked (the fact-check is pending).
    let schema_path = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\crates\doryx-insight\data\keymap-schema.json");
    let raw = fs::read_to_string(&schema_path).unwrap_or_else(|e| panic!("{}: {e}", schema_path.display()));
    let pretend = raw.replace("\"checked\": null", &format!("\"checked\": {{ \"on\": \"{DATE}\" }}"));
    let s = keymap_schema::parse(&pretend);
    println!("schema read as checked: {} files, {} bindings, {} rejected", s.files.len(), s.bindings(), s.rejected.len());
    // Hash every file the schema names (winners and copies) before reading them.
    let ix = ctx.index.clone().unwrap();
    let schema_files: std::collections::BTreeSet<String> = s
        .files
        .iter()
        .flat_map(|f| std::iter::once(f.path.clone()).chain(f.copies.clone()).chain(f.settings.clone()))
        .filter_map(|p| ix.who_provides(&p).map(|w| w.physical_path.display().to_string()))
        .collect();
    let schema_before: Vec<(String, String)> =
        schema_files.iter().filter_map(|p| fs::read(p).ok().map(|d| (p.clone(), crate::ini::sha256_hex(&d)))).collect();
    println!("schema files present in the build: {}", schema_files.len());
    core.set_keymap_schema(Some(s));
    let t = Instant::now();
    let m = core.get_key_map().unwrap();
    println!("key map with the schema: {:.0} ms", ms(t));
    phases("with the schema");
    report(&m, "schema as if checked");
    let noted = |what: &str| -> Vec<String> {
        m.bindings
            .iter()
            .filter(|b| b.reliability == KeyReliability::Schema && b.note.as_deref().is_some_and(|n| n.contains(what)))
            .map(|b| format!("{} {}", b.owner, b.setting))
            .collect()
    };
    println!("  schema values DXMod did not understand: {:?}", noted("не понял"));
    println!("  schema settings absent from their file (the mod's default applies): {:?}", noted("нет в файле"));
    println!(
        "  inactive: {:?}",
        m.bindings.iter().filter(|b| !b.active && b.source != KeySource::Copy).map(|b| format!("{} {}: {}", b.owner, b.setting, b.inactive_reason.clone().unwrap_or_default())).collect::<Vec<_>>()
    );
    // Every key file read is unchanged; so are the profile and dxmod\.
    let key_files: std::collections::BTreeSet<String> = m.bindings.iter().filter_map(|b| b.file.as_ref()).map(|f| f.path.clone()).collect();
    println!("key files on the map: {}", key_files.len());
    let hashes = |set: &std::collections::BTreeSet<String>| -> Vec<(String, String)> {
        set.iter().filter_map(|p| fs::read(p).ok().map(|d| (p.clone(), crate::ini::sha256_hex(&d)))).collect()
    };
    let _ = core.get_key_map().unwrap();
    assert_eq!(hashes(&first_files), first_before, "key files of the first map unchanged");
    assert_eq!(hashes(&schema_files), schema_before, "schema key files unchanged");
    let _ = key_files;
    assert_eq!(hash_tree(&profile_dir), profile_before, "profile unchanged");
    assert_eq!(stamp_tree(&inst.join("dxmod")), dxmod_before, "dxmod unchanged");
    let _ = ctx;
    drop(core);
    let _ = fs::remove_dir_all(&base);
}
