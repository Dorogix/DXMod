//! «Советы LOOT» on a synthetic build: an invented prelude (LOOT's anchor names, DXMod's own
//! wording) and masterlist, invented plugins, mods and Nexus ids. Nothing of the real masterlist
//! is used (it is CC BY-NC-SA).

use std::collections::HashSet;
use std::path::PathBuf;

use doryx_core::ModEntry;

use super::advice_probe::archive_nexus_id;
use super::tests::{ESM, ESP, Fixture, tes4};
use super::view::{self, Func, PathRef};
use super::*;

/// Prelude templates: the anchor names LOOT uses, texts invented for the test. `compatPatch`
/// uses the short `content: '…'` form.
const PRELUDE: &str = "\
common:
  - &patch3rdParty
    type: say
    content:
      - lang: en
        text: 'Uses **{0}** but no patch is on. Third-party patch: {1}'
      - lang: ru
        text: 'Стоит **{0}**, а патча нет. Сторонний патч: {1}'
  - &patchProvided
    type: say
    content:
      - lang: en
        text: 'Uses **{0}** but no patch is on. The patch is on this plugin''s page.'
  - &patchIncluded
    type: say
    content:
      - lang: en
        text: 'Uses **{0}** but no patch is on. The patch is in this plugin''s installer.'
  - &compatPatch
    type: say
    content: 'See the patch compilation for this mod: {0}'
  - &compatPatchForX
    type: say
    content:
      - lang: en
        text: 'See the patch compilation for {0}: {1}'
  - &alreadyInX
    type: error
    content:
      - lang: en
        text: 'Remove. Already part of {0}.'
      - lang: ru
        text: 'Удалите. Уже входит в {0}.'
  - &includesX
    type: error
    content:
      - lang: en
        text: '{0} is part of this mod.'
  - &requiresX
    type: warn
    content:
      - lang: en
        text: 'Needs: {0}'
  - &compatIssuesWithX
    type: say
    content:
      - lang: en
        text: 'Trouble with {0}.'
  - &obsolete
    type: warn
    content:
      - lang: en
        text: 'Old. Get the new one. {0}'
  - &optional
    type: say
    content:
      - lang: en
        text: 'This plugin can be left out.'
";

const NEXUS: &str = "https://www.nexusmods.com/skyrimspecialedition/mods";

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// The masterlist; `stalls_page` changes the text of one message.
fn masterlist(stalls_page: u32) -> String {
    let dirty = crc32(&tes4(ESP, &["Skyrim.esm"]));
    let high = crc32(b"high");
    format!(
        r#"prelude:
  common: []
globals:
  - <<: *compatPatchForX
    subs: [ 'Northern Halls', '[Halls Patch Pack]({NEXUS}/900060)' ]
    condition: 'active("Hearth.esp")'
plugins:
  - name: 'Stalls.esp'
    msg:
      - <<: *patch3rdParty
        subs: [ 'Northern Reach', '[Stalls - Reach Patch]({NEXUS}/{stalls_page})' ]
        condition: 'active("Reach.esm") and not (active("Stalls - Reach Patch.esp") or active("OffReq.esp"))'
  - name: 'Roads.esp'
    msg:
      - <<: *patch3rdParty
        subs: [ 'Lantern Paths', '[Roads Patches]({NEXUS}/900002)' ]
        condition: 'active("Lanterns.esp") and not active("Roads - Lantern Patch.esp")'
  - name: 'Bells.esp'
    msg:
      - <<: *patch3rdParty
        subs: [ 'Northern Reach', '[Bells Patches]({NEXUS}/900003)' ]
        condition: 'active("Reach.esm") and not active("Bells - Reach Patch.esp")'
  - name: 'Embers.esp'
    msg:
      - <<: *patch3rdParty
        subs: [ 'Campfire Life', '[Embers Patches]({NEXUS}/900004)' ]
        condition: 'active("Campfire.esm") and not active("EmbersOld-Campfire Patch.esp")'
  - name: 'Helmets.esp'
    msg:
      - <<: *patch3rdParty
        subs: [ 'Armors', '[Helmet Patches]({NEXUS}/900005)' ]
        condition: 'active("Armors.esp") and not active("Helmets - Armors.esp")'
  - name: 'Frost.esp'
    msg:
      - <<: *patch3rdParty
        subs: [ 'Northern Reach', '[Frost Reach Bridge]({NEXUS}/900040)' ]
        condition: 'active("Reach.esm") and not active("Frost - Reach.esp")'
  - name: 'Cooking.esp'
    msg:
      - <<: *patchIncluded
        subs: [ 'Hearth Tales' ]
        condition: 'active("Hearth.esp") and not active("Cooking - Hearth.esp")'
  - name: 'Runes.esp'
    url: [ '{NEXUS}/900020' ]
    msg:
      - <<: *patchProvided
        subs: [ 'Blood Visuals' ]
        condition: 'active("Blood.esp") and not active("Runes - Blood.esp")'
  - name: 'Hearth.esp'
    msg:
      - <<: *compatPatch
        subs: [ '[Classic Patch Hub]({NEXUS}/900011)' ]
  - name: 'Shrine.esp'
    msg:
      - <<: *alreadyInX
        subs: [ 'Shrines AIO.esp' ]
        condition: 'active("Shrines AIO.esp")'
  - name: 'Grimoire All.esp'
    msg:
      - <<: *includesX
        subs: [ 'Grimoire Fire.esp' ]
        condition: 'active("Grimoire Fire.esp")'
  - name: 'Light.esp'
    msg:
      - <<: *requiresX
        subs: [ '[Particle Pack]({NEXUS}/900030)' ]
      - type: say
        content: 'The newer loader DLL is deployed.'
        condition: 'checksum("../SKSE/x.dll", {high:08X})'
    req:
      - 'Particles.esp'
      - '../skse64_loader.exe'
      - 'OffReq.esp'
  - name: 'Follower.esp'
    msg:
      - <<: *compatIssuesWithX
        subs: [ 'Horse Comfort' ]
        condition: 'active("Horses.esp")'
    inc: [ 'Horses.esp', 'Gone.esp' ]
  - name: 'Herbs.esp'
    msg:
      - <<: *optional
      - <<: *obsolete
        subs: [ '[Herbs 2]({NEXUS}/900050)' ]
      - type: say
        content: 'A note nobody templated.'
  - name: 'Dirty.esp'
    dirty:
      - crc: 0x{dirty:08X}
        util: 'SSEEdit 4.1'
        itm: 3
        udr: 1
  - name: 'Clean.esp'
    dirty:
      - crc: 0xDEADBEEF
        util: 'SSEEdit 4.1'
        itm: 9
"#
    )
}

/// The build. Mods with plugins (all enabled), and four more: «SKSE» and «SKSE Old» (Root
/// folders, «SKSE» wins), «Roads Patches» (disabled, holds the patch LOOT looks for), «Frost
/// Reach Bridge» (the patch page's Nexus id), «Classic Patch Hub Files» (the hub's id only in the
/// archive name). «Camp Cooking»'s install archive is in the downloads folder.
fn build() -> Fixture {
    let plugins: &[super::tests::P] = &[
        ("Market Stalls", "Stalls.esp", ESP, &[]),
        ("Northern Reach", "Reach.esm", ESM, &[]),
        ("Quiet Roads", "Roads.esp", ESP, &[]),
        ("Lantern Paths", "Lanterns.esp", ESP, &[]),
        ("Frost Bells", "Bells.esp", ESP, &[]),
        ("Frost Bells", "Bells - Reach Patch.esp", ESP, &["Reach.esm", "Bells.esp"]),
        ("Ember Lights", "Embers.esp", ESP, &[]),
        ("Ember Lights", "Embers - Patch - Campfire.esp", ESP, &["Campfire.esm", "Embers.esp"]),
        ("Campfire Life", "Campfire.esm", ESM, &[]),
        ("Helmets", "Helmets.esp", ESP, &[]),
        ("Armors", "Armors.esp", ESP, &[]),
        ("Synthesis Output", "Synthesis.esp", ESP, &["Helmets.esp", "Armors.esp"]),
        ("Frost Paths", "Frost.esp", ESP, &[]),
        ("Camp Cooking", "Cooking.esp", ESP, &[]),
        ("Hearth Tales", "Hearth.esp", ESP, &[]),
        ("Rune Magic", "Runes.esp", ESP, &[]),
        ("Blood Visuals", "Blood.esp", ESP, &[]),
        ("Shrine of Dawn", "Shrine.esp", ESP, &[]),
        ("Shrines AIO", "Shrines AIO.esp", ESP, &[]),
        ("Grimoire", "Grimoire All.esp", ESP, &[]),
        ("Grimoire", "Grimoire Fire.esp", ESP, &[]),
        ("Light Particles", "Light.esp", ESP, &[]),
        ("Light Particles", "OffReq.esp", ESP, &[]),
        ("Follower Frame", "Follower.esp", ESP, &[]),
        ("Horse Comfort", "Horses.esp", ESP, &[]),
        ("Herbs", "Herbs.esp", ESP, &[]),
        ("Dirty Mod", "Dirty.esp", ESP, &["Skyrim.esm"]),
        ("Clean Mod", "Clean.esp", ESP, &[]),
    ];
    let order: Vec<&str> = plugins.iter().map(|p| p.1).collect();
    let f = Fixture::new(plugins, &order, &["Bells - Reach Patch.esp", "OffReq.esp"], &[]);
    f.write("mods/SKSE/Root/skse64_loader.exe", "loader");
    f.write("mods/SKSE/Root/SKSE/x.dll", "high");
    f.write("mods/SKSE Old/Root/SKSE/x.dll", "low");
    f.write("mods/SKSE Old/Root/only_old.txt", "old");
    f.write("mods/Roads Patches/Roads - Lantern Patch.esp", tes4(ESP, &["Roads.esp", "Lanterns.esp"]));
    f.write("mods/Frost Reach Bridge/meta.ini", "[General]\r\nmodid=900040\r\n");
    f.write("mods/Frost Reach Bridge/textures/bridge.dds", "dds");
    f.write(
        "mods/Classic Patch Hub Files/meta.ini",
        "[General]\r\nmodid=0\r\ninstallationFile=Classic Patch Hub 900011 1.2 2026-07-06T03-21Z abc.7z\r\n",
    );
    f.write("mods/Classic Patch Hub Files/Hub Patch.txt", "x");
    f.write(
        "mods/Camp Cooking/meta.ini",
        "[General]\r\nmodid=900007\r\ninstallationFile=Camp Cooking-900007-1-0-1700000000.7z\r\n",
    );
    f.write("downloads/Camp Cooking-900007-1-0-1700000000.7z", "7z");
    let modlist = std::fs::read_to_string(f.root.join("profiles/Default/modlist.txt")).unwrap();
    f.write(
        "profiles/Default/modlist.txt",
        format!("{modlist}+SKSE\r\n+SKSE Old\r\n-Roads Patches\r\n+Frost Reach Bridge\r\n+Classic Patch Hub Files\r\n"),
    );
    f.masterlist(&masterlist(900_001));
    std::fs::write(masterlist_dir(&f.loot_dir()).join("prelude.yaml"), PRELUDE).unwrap();
    f
}

/// `meta.ini` id, then the id in the install archive's name (the app passes the one page it
/// reads from both and the page URL).
fn nexus_ids(m: &ModEntry) -> Vec<i64> {
    let meta = m.meta.as_ref();
    let mut v: Vec<i64> = meta.and_then(|x| x.mod_id).filter(|&i| i > 0).into_iter().collect();
    v.extend(meta.and_then(|x| x.installation_file.as_deref()).and_then(archive_nexus_id));
    v
}

/// Root folders of enabled mods, highest priority first.
fn roots(prof: &doryx_core::LoadedProfile) -> Vec<PathBuf> {
    let mut mods: Vec<&ModEntry> = prof.mods.iter().filter(|m| m.enabled && !m.is_separator).collect();
    mods.sort_by_key(|m| std::cmp::Reverse(m.priority));
    mods.iter().filter_map(|m| m.path.as_ref().map(|p| p.join("Root"))).filter(|p| p.is_dir()).collect()
}

fn run(f: &Fixture, with_roots: bool) -> LootAdvice {
    let (inst, prof, list) = f.open();
    let loot = f.loot_dir();
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: &loot };
    let roots = if with_roots { roots(&prof) } else { Vec::new() };
    let input = AdviceInput { roots: &roots, nexus_ids: &nexus_ids };
    advice(&ctx, &input, &|_, _| {}).unwrap()
}

fn find<'a>(a: &'a LootAdvice, plugin: &str, anchor: &str) -> &'a LootAdviceItem {
    a.items
        .iter()
        .find(|i| i.plugin.as_deref() == Some(plugin) && i.id.split('|').nth(1) == Some(anchor))
        .unwrap_or_else(|| panic!("no {plugin} {anchor} in {:#?}", a.items.iter().map(|i| &i.id).collect::<Vec<_>>()))
}

fn has(it: &LootAdviceItem, needle: &str) -> bool {
    it.evidence.iter().any(|e| e.contains(needle))
}

#[test]
fn advice_classifies_resolves_and_orders() {
    let f = build();
    let a = run(&f, true);
    assert!(a.notes.is_empty(), "{:?}", a.notes);
    assert!(a.masterlist.present && a.checked_at.is_some());

    // patch, absent: the Nexus page of the link, LOOT's Russian text.
    let it = find(&a, "Stalls.esp", "patch3rdParty");
    assert_eq!((it.group, it.status, it.severity), (AdviceGroup::Patch, Some(PatchStatus::Absent), AdviceSeverity::Say));
    assert_eq!(it.title, "Нет патча: Market Stalls + Northern Reach");
    assert_eq!(it.mod_name.as_deref(), Some("Market Stalls"));
    assert!(it.text.starts_with("Стоит **Northern Reach**, а патча нет."), "{}", it.text);
    assert!(it.english.starts_with("Uses **Northern Reach**"), "{}", it.english);
    assert_eq!(it.links, [format!("{NEXUS}/900001")]);
    assert_eq!((it.nexus_mod_id, it.action.clone()), (Some(900_001), Some(AdviceAction::OpenNexus { mod_id: 900_001 })));
    assert!(has(it, "активны «Stalls.esp» и «Reach.esm»"), "{:?}", it.evidence);
    assert!(has(it, "LOOT проверяет «Stalls - Reach Patch.esp» — такого плагина в сборке нет"), "{:?}", it.evidence);
    assert!(has(it, "ни один активный плагин не использует «Stalls.esp» и «Reach.esm» как мастера"), "{:?}", it.evidence);
    assert!(has(it, "мода со страницы 900001 в сборке нет"));
    assert!(it.evidence.last().unwrap().starts_with("условие LOOT: active(\"Reach.esm\")"));
    assert!(it.id.starts_with("Stalls.esp|patch3rdParty|") && it.id.len() == "Stalls.esp|patch3rdParty|".len() + 8, "{}", it.id);

    // `OffReq.esp` is off too but masters neither side: not the patch, so still absent.
    assert!(!has(it, "OffReq.esp»"), "{:?}", it.evidence);

    // disabled: in a disabled mod, and in the list but inactive.
    let it = find(&a, "Roads.esp", "patch3rdParty");
    assert_eq!(it.status, Some(PatchStatus::Disabled));
    assert_eq!(it.title, "Патч выключен: Quiet Roads + Lantern Paths");
    assert_eq!(it.action, Some(AdviceAction::EnablePlugin { plugin: "Roads - Lantern Patch.esp".into() }));
    assert!(has(it, "«Roads - Lantern Patch.esp» лежит в выключенном моде «Roads Patches»"), "{:?}", it.evidence);
    let it = find(&a, "Bells.esp", "patch3rdParty");
    assert_eq!(it.status, Some(PatchStatus::Disabled));
    assert_eq!(it.action, Some(AdviceAction::EnablePlugin { plugin: "Bells - Reach Patch.esp".into() }));
    assert!(has(it, "есть в сборке, но выключен (мод «Frost Bells»)"), "{:?}", it.evidence);

    // covered: an active plugin masters both. A mod from the patch page alone is only a hint (review fix): the
    // patch stays absent, with the reason.
    let it = find(&a, "Embers.esp", "patch3rdParty");
    assert_eq!((it.status, it.action.clone()), (Some(PatchStatus::Covered), None));
    assert_eq!(it.title, "Похоже, уже есть: Ember Lights + Campfire Life");
    assert!(has(it, "активен «Embers - Patch - Campfire.esp» (мастера: Campfire.esm, Embers.esp)"), "{:?}", it.evidence);
    assert!(has(it, "LOOT проверяет «EmbersOld-Campfire Patch.esp»"), "{:?}", it.evidence);
    let it = find(&a, "Frost.esp", "patch3rdParty");
    assert_eq!(it.status, Some(PatchStatus::Absent));
    assert_eq!(it.action, Some(AdviceAction::OpenNexus { mod_id: 900040 }));
    assert!(has(it, "мод «Frost Reach Bridge» со страницы патча (Nexus 900040) стоит, но плагина патча нет"), "{:?}", it.evidence);
    assert!(!has(it, "мода со страницы 900040"), "no contradicting line: {:?}", it.evidence);

    // A generator output that masters both is not a patch.
    let it = find(&a, "Helmets.esp", "patch3rdParty");
    assert_eq!(it.status, Some(PatchStatus::Absent));
    assert!(has(it, "кроме генераторов «Synthesis.esp»"), "{:?}", it.evidence);

    // in-installer: LOOT says the installer has it, the archive is on disk.
    let it = find(&a, "Cooking.esp", "patchIncluded");
    assert_eq!(it.status, Some(PatchStatus::InInstaller));
    assert_eq!(it.title, "Патч есть в установщике: Camp Cooking + Hearth Tales");
    assert_eq!(it.nexus_mod_id, Some(900_007), "the advising mod's own page");
    match &it.action {
        Some(AdviceAction::Reinstall { mod_name, archive }) => {
            assert_eq!(mod_name, "Camp Cooking");
            assert!(archive.ends_with("Camp Cooking-900007-1-0-1700000000.7z"), "{archive}");
        }
        other => panic!("{other:?}"),
    }
    // patchProvided: the plugin's own page (its LOOT location).
    let it = find(&a, "Runes.esp", "patchProvided");
    assert_eq!((it.status, it.nexus_mod_id), (Some(PatchStatus::Absent), Some(900_020)));
    assert_eq!(it.action, Some(AdviceAction::OpenNexus { mod_id: 900_020 }));
    assert_eq!(it.text, it.english, "no Russian text in the prelude: English");

    // patch-hub: installed (the id only in the archive name) / absent (general message).
    let it = find(&a, "Hearth.esp", "compatPatch");
    assert_eq!((it.group, it.status), (AdviceGroup::PatchHub, Some(PatchStatus::HubInstalled)));
    assert_eq!(it.title, "Сборник патчей: Classic Patch Hub");
    assert!(has(it, "стоит мод «Classic Patch Hub Files» (страница 900011)"), "{:?}", it.evidence);
    let it = a.items.iter().find(|i| i.id.starts_with("general|compatPatchForX|")).expect("general hub");
    assert_eq!((it.plugin.clone(), it.status), (None, Some(PatchStatus::Absent)));
    assert_eq!(it.title, "Сборник патчей: Halls Patch Pack");
    assert_eq!(it.action, Some(AdviceAction::OpenNexus { mod_id: 900_060 }));

    // redundant → «Выключить» of the extra plugin.
    let it = find(&a, "Shrine.esp", "alreadyInX");
    assert_eq!((it.group, it.severity), (AdviceGroup::Redundant, AdviceSeverity::Error));
    assert_eq!(it.title, "Лишний плагин: Shrine.esp");
    assert_eq!(it.text, "Удалите. Уже входит в Shrines AIO.esp.");
    assert_eq!(it.action, Some(AdviceAction::DisablePlugin { plugin: "Shrine.esp".into() }));
    assert!(has(it, "«Shrine.esp» уже входит в «Shrines AIO.esp» — оба активны"), "{:?}", it.evidence);
    let it = find(&a, "Grimoire All.esp", "includesX");
    assert_eq!(it.title, "Лишний плагин: Grimoire Fire.esp");
    assert_eq!(it.action, Some(AdviceAction::DisablePlugin { plugin: "Grimoire Fire.esp".into() }));

    // missing: a message, a failed req, a req inactive; the Root req is satisfied.
    let it = find(&a, "Light.esp", "requiresX");
    assert_eq!((it.group, it.severity), (AdviceGroup::Missing, AdviceSeverity::Warn));
    assert_eq!(it.title, "Не хватает: Particle Pack");
    assert_eq!(it.action, Some(AdviceAction::OpenNexus { mod_id: 900_030 }));
    let reqs: Vec<&LootAdviceItem> = a.items.iter().filter(|i| i.id.starts_with("Light.esp|req|")).collect();
    assert_eq!(reqs.len(), 2, "{reqs:#?}");
    let missing = reqs.iter().find(|i| i.title == "Не хватает: Particles.esp").expect("Particles.esp");
    assert_eq!((missing.severity, missing.action.clone()), (AdviceSeverity::Error, None));
    assert_eq!(missing.english, "This plugin requires \"Particles.esp\" to be installed, but it is missing.");
    let off = reqs.iter().find(|i| i.title == "Нужный плагин выключен: OffReq.esp").expect("OffReq.esp");
    assert_eq!(off.action, Some(AdviceAction::EnablePlugin { plugin: "OffReq.esp".into() }));
    // Root mapping: the winning `Root\SKSE\x.dll` («SKSE», not «SKSE Old») is what LOOT reads.
    let it = a.items.iter().find(|i| i.english == "The newer loader DLL is deployed.").expect("Root checksum message");
    assert_eq!((it.group, it.title.as_str()), (AdviceGroup::Note, "Заметка LOOT: Light.esp"));
    assert!(it.id.starts_with("Light.esp|custom|"), "{}", it.id);

    // conflict: a message and a present `inc` (`Gone.esp` is not there).
    let it = find(&a, "Follower.esp", "compatIssuesWithX");
    assert_eq!((it.group, it.title.as_str()), (AdviceGroup::Conflict, "Совместимость: Follower Frame и Horse Comfort"));
    let incs: Vec<&LootAdviceItem> = a.items.iter().filter(|i| i.id.starts_with("Follower.esp|inc|")).collect();
    assert_eq!(incs.len(), 1);
    assert_eq!((incs[0].severity, incs[0].title.as_str()), (AdviceSeverity::Error, "Совместимость: Follower Frame и Horses.esp"));

    // outdated, notes, dirty.
    let it = find(&a, "Herbs.esp", "obsolete");
    assert_eq!((it.group, it.title.as_str()), (AdviceGroup::Outdated, "Устаревшая версия: Herbs"));
    assert_eq!(it.action, Some(AdviceAction::OpenNexus { mod_id: 900_050 }));
    assert_eq!(find(&a, "Herbs.esp", "optional").group, AdviceGroup::Note);
    assert_eq!(find(&a, "Herbs.esp", "custom").title, "Заметка LOOT: Herbs.esp");
    let it = find(&a, "Dirty.esp", "dirty");
    assert_eq!((it.group, it.severity), (AdviceGroup::Dirty, AdviceSeverity::Warn));
    assert_eq!(it.title, "Грязный плагин: Dirty.esp");
    assert!(it.text.contains("3 ITM-записи, 1 удалённая ссылка") && it.text.contains("SSEEdit 4.1"), "{}", it.text);
    assert!(!a.items.iter().any(|i| i.plugin.as_deref() == Some("Clean.esp")), "a CRC that does not match");

    // counts and order: errors, patches, the rest.
    assert_eq!(a.counts, AdviceCounts { patches: 7, errors: 5, notes: 3, hidden: 0 });
    let first_non_error = a.items.iter().position(|i| i.severity != AdviceSeverity::Error).unwrap();
    assert_eq!(first_non_error, 5);
    assert!(a.items[5..12].iter().all(|i| i.counts_as_patch()), "{:#?}", a.items.iter().map(|i| &i.title).collect::<Vec<_>>());
    assert_eq!(a.items.last().map(|i| i.group), Some(AdviceGroup::Note));
    // Each group came out of a template.
    let groups: HashSet<AdviceGroup> = a.items.iter().map(|i| i.group).collect();
    assert_eq!(groups.len(), 8, "{groups:?}");

    // The scratch folder is gone.
    let left: Vec<_> = std::fs::read_dir(masterlist_dir(&f.loot_dir())).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 2, "masterlist + prelude only: {left:?}");
}

#[test]
fn root_files_satisfy_requirements_only_when_mapped() {
    let f = build();
    let without = run(&f, false);
    let loader = without.items.iter().find(|i| i.title == "Не хватает: ../skse64_loader.exe").expect("missing without Root");
    assert!(has(loader, "(с учётом папок Root)"), "{:?}", loader.evidence);
    assert!(!without.items.iter().any(|i| i.english == "The newer loader DLL is deployed."));
    let with = run(&f, true);
    assert!(!with.items.iter().any(|i| i.title.contains("skse64_loader")));
    assert_eq!(with.counts.errors, without.counts.errors - 1);
}

#[test]
fn ids_are_stable_and_follow_the_text() {
    let f = build();
    let a = run(&f, true);
    let b = run(&f, true);
    assert_eq!(a.items, b.items, "same build, same advice");
    let stalls = find(&a, "Stalls.esp", "patch3rdParty").id.clone();
    let roads = find(&a, "Roads.esp", "patch3rdParty").id.clone();
    // LOOT changes one message's link: only that id changes.
    f.masterlist(&masterlist(900_099));
    let c = run(&f, true);
    assert_ne!(find(&c, "Stalls.esp", "patch3rdParty").id, stalls);
    assert_eq!(find(&c, "Stalls.esp", "patch3rdParty").nexus_mod_id, Some(900_099));
    assert_eq!(find(&c, "Roads.esp", "patch3rdParty").id, roads);
    // Hidden flags and counts.
    let mut c = c;
    c.apply_hidden(&HashSet::from([roads.clone(), find(&c, "Shrine.esp", "alreadyInX").id.clone()]));
    assert_eq!(c.counts, AdviceCounts { patches: 6, errors: 4, notes: 3, hidden: 2 });
    assert!(find(&c, "Roads.esp", "patch3rdParty").hidden);
}

/// A «patch in this plugin's installer» advice without a LOOT location names the mod's own page
/// as the caller gives it (DXMod: the page of its `meta.ini`, not MO2's `modid=10` read from the
/// date of an archive name), not the raw `modid`; the page match follows it too.
#[test]
fn own_page_is_the_page_the_caller_gives() {
    let f = build();
    let (inst, prof, list) = f.open();
    let loot = f.loot_dir();
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: &loot };
    let roots = roots(&prof);
    // «Camp Cooking»'s meta.ini says 900007; its page here is 151441. «Frost Reach Bridge» has no
    // page at all.
    let pages = |m: &ModEntry| match m.name.as_str() {
        "Camp Cooking" => vec![151_441],
        "Frost Reach Bridge" => Vec::new(),
        _ => nexus_ids(m),
    };
    let input = AdviceInput { roots: &roots, nexus_ids: &pages };
    let a = advice(&ctx, &input, &|_, _| {}).unwrap();
    assert_eq!(find(&a, "Cooking.esp", "patchIncluded").nexus_mod_id, Some(151_441));
    let frost = find(&a, "Frost.esp", "patch3rdParty");
    assert!(has(frost, "мода со страницы 900040 в сборке нет"), "{:?}", frost.evidence);
    // The defaults: the meta.ini id.
    assert_eq!(find(&run(&f, true), "Cooking.esp", "patchIncluded").nexus_mod_id, Some(900_007));
}

#[test]
fn no_or_broken_masterlist_is_a_note() {
    let f = build();
    std::fs::remove_file(masterlist_dir(&f.loot_dir()).join("masterlist.yaml")).unwrap();
    let a = run(&f, true);
    assert!(a.items.is_empty() && !a.masterlist.present);
    assert_eq!(a.notes, [NOTE_NO_MASTERLIST]);
    f.masterlist("plugins: [ this is: not: yaml");
    let a = run(&f, true);
    assert!(a.items.is_empty());
    assert_eq!(a.notes.first().map(String::as_str), Some(NOTE_UNREADABLE), "{:?}", a.notes);
}

#[test]
fn root_mapping_mirrors_the_winning_file() {
    let f = Fixture::new(&[], &[], &[], &[]);
    f.write("high/Root/skse/x.dll", "high");
    f.write("low/Root/SKSE/X.DLL", "low");
    f.write("low/Root/only_low.txt", "low");
    f.write("low/Root/skse64_loader.exe", "loader");
    f.write("high/Root/view/evil.txt", "no");
    let parent = f.root.join("scratch");
    std::fs::create_dir_all(parent.join("view")).unwrap();
    let r = |func, path: &str| PathRef { func, path: path.into() };
    let refs = [
        r(Func::Checksum, "../SKSE/x.dll"),
        r(Func::File, "../only_low.txt"),
        r(Func::File, r"../skse(64|vr)_loader\.exe"),
        r(Func::File, "../view/evil.txt"),
        r(Func::File, "../../up.txt"),
        r(Func::File, "Data.esp"),
    ];
    let roots = [f.root.join("high/Root"), f.root.join("low/Root")];
    let s = view::map_root(&refs, &roots, &parent).unwrap();
    assert_eq!(std::fs::read(parent.join("SKSE/x.dll")).unwrap(), b"high", "content check: a copy of the winner");
    assert_eq!(std::fs::read(parent.join("only_low.txt")).unwrap(), b"", "existence check: a placeholder");
    assert!(parent.join("skse64_loader.exe").is_file(), "regex names are matched");
    assert!(!parent.join("view/evil.txt").exists(), "session folders are never written");
    assert_eq!(s.mapped.len(), 3, "{:?}", s.mapped);
    assert_eq!(view::map_root(&refs, &[], &parent).unwrap().mapped.len(), 0);
}
