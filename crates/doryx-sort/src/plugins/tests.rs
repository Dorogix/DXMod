//! Tests on synthetic MO2 instances (tiny generated plugins) and, `#[ignore]`d, on the real
//! build (read-only).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use doryx_core::modlist::MO2_HEADER;
use doryx_core::{Instance, LoadedProfile, PluginList};

use super::view::{self, Func, PathRef};
use super::*;
use crate::{Confidence, Relation, RuleSource, SortMove, SortRule, WarningKind};

pub(super) struct Fixture {
    pub(super) root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(self.loot_dir());
    }
}

/// A minimal SSE plugin: TES4 header only (HEDR, CNAM, MAST/DATA, SNAM).
pub(super) fn tes4(flags: u32, masters: &[&str]) -> Vec<u8> {
    fn sub(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(ty);
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
    }
    let mut body = Vec::new();
    let mut hedr = Vec::new();
    hedr.extend_from_slice(&1.71f32.to_le_bytes());
    hedr.extend_from_slice(&0i32.to_le_bytes());
    hedr.extend_from_slice(&0x800u32.to_le_bytes());
    sub(&mut body, b"HEDR", &hedr);
    sub(&mut body, b"CNAM", b"tester\0");
    for m in masters {
        let mut z = m.as_bytes().to_vec();
        z.push(0);
        sub(&mut body, b"MAST", &z);
        sub(&mut body, b"DATA", &[0u8; 8]);
    }
    sub(&mut body, b"SNAM", b"synthetic plugin\0");
    let mut out = b"TES4".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(&44u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

pub(super) const ESM: u32 = 0x1;
pub(super) const ESP: u32 = 0;

/// A plugin in a mod folder: (mod, file, header flags, masters).
pub(super) type P<'a> = (&'a str, &'a str, u32, &'a [&'a str]);

impl Fixture {
    /// Builds an instance with Skyrim.esm + Update.esm in the game Data, the given plugins in
    /// mod folders, `order` as `loadorder.txt` (base masters prepended) and every plugin
    /// active except `inactive`.
    pub(super) fn new(plugins: &[P], order: &[&str], inactive: &[&str], locked: &[(&str, u32)]) -> Fixture {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "doryx-sort-plugins-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let f = Fixture { root };
        let _ = std::fs::remove_dir_all(f.loot_dir());
        let game = f.root.join("Stock Game");
        let game_escaped = game.to_string_lossy().replace('\\', "\\\\");
        f.write(
            "ModOrganizer.ini",
            format!(
                "[General]\r\ngameName=Skyrim Special Edition\r\nselected_profile=@ByteArray(Default)\r\n\
                 gamePath=@ByteArray({game_escaped})\r\nversion=2.5.2\r\n\r\n[Settings]\r\nlog_level=1\r\n"
            ),
        );
        f.write("Stock Game/SkyrimSE.exe", "");
        f.write("Stock Game/Data/Skyrim.esm", tes4(ESM, &[]));
        f.write("Stock Game/Data/Update.esm", tes4(ESM, &["Skyrim.esm"]));
        let mut mods: Vec<&str> = Vec::new();
        for (m, file, flags, masters) in plugins {
            f.write(&format!("mods/{m}/{file}"), tes4(*flags, masters));
            if !mods.contains(m) {
                mods.push(m);
            }
        }
        // modlist.txt: first line = highest priority; later mods in `plugins` win.
        let mut modlist = format!("{MO2_HEADER}\r\n");
        for m in mods.iter().rev() {
            modlist.push_str(&format!("+{m}\r\n"));
        }
        f.write("profiles/Default/modlist.txt", modlist);
        let mut lo = format!("{MO2_HEADER}\r\nSkyrim.esm\r\nUpdate.esm\r\n");
        let mut pt = format!("{MO2_HEADER}\r\n");
        for name in order {
            lo.push_str(&format!("{name}\r\n"));
            let star = if inactive.contains(name) { "" } else { "*" };
            pt.push_str(&format!("{star}{name}\r\n"));
        }
        f.write("profiles/Default/loadorder.txt", lo);
        f.write("profiles/Default/plugins.txt", pt);
        let mut lk = format!("{MO2_HEADER}\r\n");
        for (name, idx) in locked {
            lk.push_str(&format!("{name}|{idx}\r\n"));
        }
        f.write("profiles/Default/lockedorder.txt", lk);
        f
    }

    pub(super) fn write(&self, rel: &str, data: impl AsRef<[u8]>) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    /// DXMod's LOOT folder: outside the instance (inside is refused).
    pub(super) fn loot_dir(&self) -> PathBuf {
        PathBuf::from(format!("{}-dxmod-loot", self.root.display()))
    }

    pub(super) fn masterlist(&self, yaml: &str) {
        let p = masterlist_dir(&self.loot_dir()).join("masterlist.yaml");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, yaml).unwrap();
    }

    pub(super) fn open(&self) -> (Instance, LoadedProfile, PluginList) {
        let inst = Instance::open(&self.root).unwrap();
        let prof = inst.load_profile(None).unwrap();
        let list = PluginList::load(&inst, &prof, None);
        (inst, prof, list)
    }
}

fn run(f: &Fixture, style: PluginStyle, rules: &[SortRule]) -> crate::EngineOutput {
    let (inst, prof, list) = f.open();
    let loot = f.loot_dir();
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules, loot_dir: &loot };
    preview(&ctx, style, &|_, _| {}).unwrap()
}

fn applied(f: &Fixture, moves: &[SortMove]) -> Vec<String> {
    let (_, _, list) = f.open();
    let names: Vec<String> = list.plugins.iter().map(|p| p.name.clone()).collect();
    crate::order::apply_moves(&names, moves).unwrap().order
}

fn pos(order: &[String], name: &str) -> usize {
    order.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} missing"))
}

fn rule(id: &str, subject: &str, relation: Relation, target: &str) -> SortRule {
    SortRule {
        id: id.into(),
        kind: crate::ItemKind::Plugin,
        subject: subject.into(),
        relation,
        target: target.into(),
        source: RuleSource::User,
        note: Some("проверено".into()),
    }
}

#[test]
fn fix_moves_master_above_dependent_without_masterlist() {
    let f = Fixture::new(
        &[
            ("A", "A.esm", ESM, &["Skyrim.esm"]),
            ("B", "B.esp", ESP, &["Skyrim.esm", "A.esm"]),
            ("C", "C.esp", ESP, &[]),
            ("D", "Off.esp", ESP, &["Gone.esm"]),
        ],
        &["B.esp", "A.esm", "C.esp", "Off.esp"],
        &["Off.esp"],
        &[],
    );
    let out = run(&f, PluginStyle::Fix, &[]);
    assert_eq!(out.moves.len(), 1, "{:#?}", out.moves);
    let m = &out.moves[0];
    assert_eq!(m.confidence, Confidence::High);
    assert!(m.reason.contains("A.esm") && m.reason.contains("B.esp"), "{}", m.reason);
    assert!(!m.related.contains(&m.name), "related lists the other plugin only");
    let order = applied(&f, &out.moves);
    assert!(pos(&order, "A.esm") < pos(&order, "B.esp"));
    assert_eq!(pos(&order, "Off.esp"), 5, "inactive plugins keep their place");
    // no masterlist: a warning, the masters still fixed; inactive Off.esp's missing master is
    // not reported (rules only concern enabled plugins).
    assert!(out.warnings.iter().any(|w| w.kind == WarningKind::Masterlist));
    assert!(!out.warnings.iter().any(|w| w.kind == WarningKind::MissingMaster));
}

#[test]
fn fix_reports_missing_and_disabled_masters() {
    let f = Fixture::new(
        &[
            ("A", "A.esm", ESM, &[]),
            ("B", "B.esp", ESP, &["A.esm"]),
            ("C", "C.esp", ESP, &["Gone.esm"]),
        ],
        &["A.esm", "B.esp", "C.esp"],
        &["A.esm"],
        &[],
    );
    let out = run(&f, PluginStyle::Fix, &[]);
    assert!(out.moves.is_empty());
    let missing: Vec<&str> = out
        .warnings
        .iter()
        .filter(|w| w.kind == WarningKind::MissingMaster)
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(missing.len(), 2, "{missing:?}");
    assert!(missing.iter().any(|t| t.contains("выключен")));
    assert!(missing.iter().any(|t| t.contains("Gone.esm")));
}

#[test]
fn fix_puts_master_files_before_regular_plugins() {
    // M.esp carries the master flag but sits among regular plugins.
    let f = Fixture::new(
        &[("A", "A.esp", ESP, &[]), ("M", "M.esp", ESM, &[]), ("B", "B.esp", ESP, &[])],
        &["A.esp", "M.esp", "B.esp"],
        &[],
        &[],
    );
    let out = run(&f, PluginStyle::Fix, &[]);
    assert_eq!(out.moves.len(), 1, "{:#?}", out.moves);
    assert_eq!(out.moves[0].confidence, Confidence::High);
    assert!(out.moves[0].reason.contains("мастер-файлы"));
    let order = applied(&f, &out.moves);
    assert!(pos(&order, "M.esp") < pos(&order, "A.esp"));
}

const MASTERLIST: &str = r#"
groups:
  - name: default
  - name: late
    after: [ default ]
plugins:
  - name: 'B.esp'
    after:
      - name: 'C.esp'
        condition: 'active("C.esp")'
  - name: 'D.esp'
    after:
      - name: 'E.esp'
        condition: 'file("NotThere.esp")'
  - name: 'F.esp'
    req: [ 'G.esp' ]
  - name: 'H.esp'
    after:
      - name: 'I.esp'
        condition: 'many("Patch.*\.esp") and file("textures/x.dds")'
  - name: 'J.esp'
    req: [ 'Missing.esp' ]
  - name: 'K.esp'
    group: late
"#;

fn masterlist_fixture() -> Fixture {
    let f = Fixture::new(
        &[
            ("B", "B.esp", ESP, &[]),
            ("C", "C.esp", ESP, &[]),
            ("D", "D.esp", ESP, &[]),
            ("E", "E.esp", ESP, &[]),
            ("F", "F.esp", ESP, &[]),
            ("G", "G.esp", ESP, &[]),
            ("H", "H.esp", ESP, &[]),
            ("I", "I.esp", ESP, &[]),
            ("P1", "Patch1.esp", ESP, &[]),
            ("P2", "Patch2.esp", ESP, &[]),
            ("J", "J.esp", ESP, &[]),
            ("K", "K.esp", ESP, &[]),
            ("L", "L.esp", ESP, &[]),
        ],
        &[
            "K.esp", "B.esp", "C.esp", "D.esp", "E.esp", "F.esp", "G.esp", "H.esp", "I.esp",
            "Patch1.esp", "Patch2.esp", "J.esp", "L.esp",
        ],
        &[],
        &[],
    );
    // A loose file in a third mod: many() needs files from two folders, file() from another.
    f.write("mods/T/textures/x.dds", "dds");
    let modlist = std::fs::read_to_string(f.root.join("profiles/Default/modlist.txt")).unwrap();
    f.write("profiles/Default/modlist.txt", modlist.replacen("\r\n", "\r\n+T\r\n", 1));
    f.masterlist(MASTERLIST);
    f
}

#[test]
fn fix_applies_masterlist_rules_whose_conditions_hold() {
    let f = masterlist_fixture();
    let out = run(&f, PluginStyle::Fix, &[]);
    let order = applied(&f, &out.moves);
    // after + active(): Medium
    assert!(pos(&order, "C.esp") < pos(&order, "B.esp"));
    // condition false: untouched
    assert!(pos(&order, "D.esp") < pos(&order, "E.esp"));
    // requirement: High
    assert!(pos(&order, "G.esp") < pos(&order, "F.esp"));
    // regex over two mod folders + a nested loose file
    assert!(pos(&order, "I.esp") < pos(&order, "H.esp"), "{:#?}", out.moves);
    // groups are not used by the fix style
    assert_eq!(pos(&order, "K.esp"), 2);
    assert_eq!(out.moves.len(), 3, "{:#?}", out.moves);
    let by = |n: &str, o: &str| {
        out.moves.iter().find(|m| m.name == n || m.name == o).unwrap_or_else(|| panic!("{n}/{o}"))
    };
    assert_eq!(by("B.esp", "C.esp").confidence, Confidence::Medium);
    assert!(by("B.esp", "C.esp").reason.contains("По правилам LOOT «B.esp» грузится после «C.esp»"));
    assert_eq!(by("F.esp", "G.esp").confidence, Confidence::High);
    assert!(out.warnings.iter().any(|w| w.text.contains("Missing.esp")), "{:#?}", out.warnings);
    assert!(!out.warnings.iter().any(|w| w.kind == WarningKind::Masterlist));
    // scratch folders are gone
    let left: Vec<_> = std::fs::read_dir(masterlist_dir(&f.loot_dir()))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, ["masterlist.yaml"], "scratch removed");
}

#[test]
fn loot_style_keeps_pinned_plugins_and_says_so() {
    let f = Fixture::new(
        &[("K", "K.esp", ESP, &[]), ("B", "B.esp", ESP, &[]), ("C", "C.esp", ESP, &[])],
        &["K.esp", "B.esp", "C.esp"],
        &[],
        &[("K.esp", 2)],
    );
    f.masterlist(
        "groups:\n  - name: default\n  - name: late\n    after: [ default ]\nplugins:\n  - name: 'K.esp'\n    group: late\n",
    );
    let out = run(&f, PluginStyle::Loot, &[]);
    assert!(out.moves.iter().all(|m| m.name != "K.esp"), "{:#?}", out.moves);
    let w = out.warnings.iter().find(|w| w.kind == WarningKind::Locked).expect("locked info");
    assert_eq!(w.names, ["K.esp"]);
}

#[test]
fn loot_style_follows_libloot_and_explains() {
    let f = masterlist_fixture();
    let out = run(&f, PluginStyle::Loot, &[]);
    let order = applied(&f, &out.moves);
    assert!(pos(&order, "C.esp") < pos(&order, "B.esp"));
    assert!(pos(&order, "G.esp") < pos(&order, "F.esp"));
    assert!(pos(&order, "I.esp") < pos(&order, "H.esp"));
    // group "late" loads after default: K.esp goes to the end
    assert_eq!(order.last().map(String::as_str), Some("K.esp"), "{order:?}");
    let k = out.moves.iter().find(|m| m.name == "K.esp").expect("K.esp moves");
    assert_eq!(k.confidence, Confidence::Medium, "{k:#?}");
    assert!(k.reason.contains("групп"), "{}", k.reason);
    for m in &out.moves {
        assert_eq!(m.selected, m.confidence != Confidence::Low);
    }
}

#[test]
fn loot_style_without_masterlist_warns_and_sorts() {
    let f = Fixture::new(
        &[("A", "A.esm", ESM, &[]), ("B", "B.esp", ESP, &["A.esm"])],
        &["B.esp", "A.esm"],
        &[],
        &[],
    );
    let out = run(&f, PluginStyle::Loot, &[]);
    assert!(out.warnings.iter().any(|w| w.kind == WarningKind::Masterlist));
    let order = applied(&f, &out.moves);
    assert!(pos(&order, "A.esm") < pos(&order, "B.esp"));
    assert!(out.moves.iter().all(|m| m.confidence == Confidence::High), "{:#?}", out.moves);
}

/// What the app does on apply: write the applied order, then `PluginList::reapply_locks`
/// (MO2's absolute-index pins). The written order must equal the preview order.
fn written_equals_preview(f: &Fixture, moves: &[SortMove]) -> Vec<String> {
    let (_, _, list) = f.open();
    assert!(list.clone().reapply_locks().is_empty(), "fixture must honour its pins");
    let order = applied(f, moves);
    let mut written = list.clone();
    written.plugins = order
        .iter()
        .map(|n| list.plugins.iter().find(|p| &p.name == n).unwrap().clone())
        .collect();
    let moved = written.reapply_locks();
    assert!(moved.is_empty(), "reapply_locks moved {moved:?}");
    let names: Vec<String> = written.plugins.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, order, "written order = preview order");
    order
}

#[test]
fn pinned_plugins_are_walls() {
    // P is pinned at active index 2 (Skyrim.esm 0, Update.esm 1).
    let f = Fixture::new(
        &[("P", "P.esp", ESP, &[]), ("X", "X.esp", ESP, &[]), ("Q", "Q.esp", ESP, &[])],
        &["P.esp", "X.esp", "Q.esp"],
        &[],
        &[("P.esp", 2)],
    );
    // Q would have to cross the pin: no move, a Locked warning.
    let rules = [rule("r1", "P.esp", Relation::Below, "Q.esp")];
    let out = run(&f, PluginStyle::Fix, &rules);
    assert!(out.moves.is_empty(), "{:#?}", out.moves);
    let w = out.warnings.iter().find(|w| w.kind == WarningKind::Locked).expect("locked warning");
    assert!(w.text.contains("«P.esp» закреплён на позиции 2 (lockedorder.txt)"), "{}", w.text);
    assert!(w.text.contains("правило «Q.esp» выше «P.esp» не применено"), "{}", w.text);
    // Inside the segment after the pin: Q and X swap, the pin keeps its index.
    let rules = [rule("r2", "X.esp", Relation::Below, "Q.esp")];
    let out = run(&f, PluginStyle::Fix, &rules);
    assert_eq!(out.moves.len(), 1, "{:#?}", out.moves);
    let m = &out.moves[0];
    assert_eq!(m.confidence, Confidence::High);
    assert_eq!(m.rule_id.as_deref(), Some("r2"));
    assert!(m.reason.contains("Ваше правило") && m.reason.contains("проверено"), "{}", m.reason);
    let order = written_equals_preview(&f, &out.moves);
    assert!(pos(&order, "P.esp") < pos(&order, "Q.esp") && pos(&order, "Q.esp") < pos(&order, "X.esp"));
    // Primaries never move either: a rule asking Skyrim.esm below X.esp is impossible.
    let rules = [rule("r3", "Skyrim.esm", Relation::Below, "X.esp")];
    let out = run(&f, PluginStyle::Fix, &rules);
    assert!(out.moves.is_empty(), "{:#?}", out.moves);
    assert!(out.warnings.iter().any(|w| w.text.contains("мастер-файлы")));
}

#[test]
fn moves_stay_inside_their_segment() {
    // M.esp (master flag) sits among regular plugins after the pin. The first regular plugin
    // of the whole list (F.esp) is above the pin: M must not jump over P to reach it.
    let f = Fixture::new(
        &[
            ("F", "F.esp", ESP, &[]),
            ("P", "P.esp", ESP, &[]),
            ("R", "R.esp", ESP, &[]),
            ("M", "M.esp", ESM, &[]),
        ],
        &["F.esp", "P.esp", "R.esp", "M.esp"],
        &[],
        &[("P.esp", 3)],
    );
    let out = run(&f, PluginStyle::Fix, &[]);
    assert_eq!(out.moves.len(), 1, "{:#?}", out.moves);
    let order = written_equals_preview(&f, &out.moves);
    assert_eq!(order[2..], ["F.esp", "P.esp", "M.esp", "R.esp"], "M stays after the pin");
    assert!(
        out.warnings.iter().any(|w| w.kind == WarningKind::Locked && w.names.contains(&"P.esp".to_owned())),
        "{:#?}",
        out.warnings
    );
    // The same list in the "loot" style: LOOT puts M above F, the chain stops at the pin.
    let out = run(&f, PluginStyle::Loot, &[]);
    let order = written_equals_preview(&f, &out.moves);
    assert_eq!(pos(&order, "P.esp"), 3);
    assert!(pos(&order, "M.esp") > 3, "{order:?}");
}

#[test]
fn place_new_stops_at_walls() {
    let f = Fixture::new(
        &[
            ("A", "A.esp", ESP, &[]),
            ("B", "B.esp", ESP, &[]),
            ("P", "P.esp", ESP, &[]),
            ("C", "C.esp", ESP, &[]),
            ("N", "N.esp", ESP, &[]),
        ],
        &["A.esp", "B.esp", "P.esp", "C.esp", "N.esp"],
        &[],
        &[("P.esp", 4)],
    );
    let (inst, prof, list) = f.open();
    let loot = f.loot_dir();
    let rules = [rule("r1", "A.esp", Relation::Below, "N.esp")];
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &rules, loot_dir: &loot };
    let out = place_new(&ctx, &["N.esp".to_owned()], &|_, _| {}).unwrap();
    assert_eq!(out.moves.len(), 1, "{:#?}", out.moves);
    assert_eq!(out.moves[0].name, "N.esp");
    let order = written_equals_preview(&f, &out.moves);
    assert_eq!(order[2..], ["A.esp", "B.esp", "P.esp", "N.esp", "C.esp"], "as high as allowed");
    let w = out.warnings.iter().find(|w| w.kind == WarningKind::Locked).expect("warning");
    assert!(w.text.contains("как можно выше") && w.text.contains("P.esp"), "{}", w.text);
}

#[test]
fn generator_outputs_keep_the_pipeline_order() {
    let f = Fixture::new(
        &[
            ("A", "A.esp", ESP, &[]),
            ("O", "Occlusion.esp", ESP, &[]),
            ("D", "DynDOLOD.esp", ESP, &[]),
            ("S", "Synthesis.esp", ESP, &[]),
            ("Z", "Late.esp", ESP, &[]),
        ],
        &["A.esp", "Occlusion.esp", "DynDOLOD.esp", "Synthesis.esp", "Late.esp"],
        &[],
        &[],
    );
    let out = run(&f, PluginStyle::Fix, &[]);
    let order = applied(&f, &out.moves);
    assert!(pos(&order, "Synthesis.esp") < pos(&order, "DynDOLOD.esp"));
    assert!(pos(&order, "DynDOLOD.esp") < pos(&order, "Occlusion.esp"));
    // plugins after the outputs are left alone in the fix style
    assert_eq!(order.last().map(String::as_str), Some("Late.esp"));
    assert!(out.moves.iter().all(|m| m.confidence == Confidence::Medium));
}

#[test]
fn place_new_moves_only_new_plugins() {
    let f = Fixture::new(
        &[
            ("A", "A.esm", ESM, &[]),
            ("Old", "Old.esp", ESP, &[]),
            ("Mid", "Mid.esp", ESP, &[]),
            ("New", "New.esp", ESP, &["Mid.esp"]),
            ("D", "DynDOLOD.esp", ESP, &[]),
            ("O", "Occlusion.esp", ESP, &[]),
            ("N2", "New2.esp", ESP, &[]),
            ("N3", "DynPatch.esp", ESP, &["DynDOLOD.esp"]),
        ],
        // Old violation (Occlusion above DynDOLOD) must stay: only new plugins move.
        &[
            "A.esm", "New.esp", "Old.esp", "Mid.esp", "Occlusion.esp", "DynDOLOD.esp", "New2.esp",
            "DynPatch.esp",
        ],
        &[],
        &[],
    );
    let (inst, prof, list) = f.open();
    let loot = f.loot_dir();
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: &loot };
    let new = ["New.esp".to_owned(), "new2.ESP".to_owned(), "DynPatch.esp".to_owned()];
    let out = place_new(&ctx, &new, &|_, _| {}).unwrap();
    let moved: HashSet<&str> = out.moves.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(moved, HashSet::from(["New.esp", "New2.esp"]), "{:#?}", out.moves);
    let order = applied(&f, &out.moves);
    assert!(pos(&order, "Mid.esp") < pos(&order, "New.esp"));
    assert!(pos(&order, "New2.esp") < pos(&order, "Occlusion.esp"));
    assert!(pos(&order, "Occlusion.esp") < pos(&order, "DynDOLOD.esp"), "old order untouched");
    assert!(out.moves.iter().all(|m| m.confidence >= Confidence::Medium));
    // a patch for a generator output stays below it, without contradicting rules
    assert!(pos(&order, "DynDOLOD.esp") < pos(&order, "DynPatch.esp"));
    assert!(!out.warnings.iter().any(|w| w.kind == WarningKind::Cycle), "{:#?}", out.warnings);
    // unknown names: nothing to do
    let none = place_new(&ctx, &["Nope.esp".to_owned()], &|_, _| {}).unwrap();
    assert!(none.moves.is_empty() && none.warnings.is_empty());
}

#[test]
fn scratch_inside_the_instance_is_refused() {
    let f = masterlist_fixture();
    let (inst, prof, list) = f.open();
    let bad = f.root.join("profiles").join("loot");
    std::fs::create_dir_all(masterlist_dir(&bad)).unwrap();
    std::fs::copy(
        masterlist_dir(&f.loot_dir()).join("masterlist.yaml"),
        masterlist_dir(&bad).join("masterlist.yaml"),
    )
    .unwrap();
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: &bad };
    assert!(preview(&ctx, PluginStyle::Loot, &|_, _| {}).unwrap_err().contains("внутри сборки"));
    let out = preview(&ctx, PluginStyle::Fix, &|_, _| {}).unwrap();
    assert!(out.warnings.iter().any(|w| w.kind == WarningKind::Loot && w.text.contains("внутри сборки")));
}

#[test]
fn masterlist_info_reads_the_local_copy() {
    let f = Fixture::new(&[], &[], &[], &[]);
    let loot = f.loot_dir();
    let info = masterlist_info(&loot);
    assert!(!info.present && info.updated.is_none() && info.revision.is_none());
    assert_eq!(info.source, MASTERLIST_URL);
    f.masterlist("plugins: []\n");
    std::fs::write(
        masterlist_dir(&loot).join("info.json"),
        r#"{"source":"https://example/masterlist.yaml","updated":"2026-11-14T08:00:00Z","revision":"8374f45853188f9fcb2e","revisionDate":"2026-11-13T01:56:58Z"}"#,
    )
    .unwrap();
    let info = masterlist_info(&loot);
    assert!(info.present);
    assert_eq!(info.updated.as_deref(), Some("2026-11-14T08:00:00Z"));
    assert_eq!(info.revision.as_deref(), Some("8374f45 (2026-11-13)"));
    let json = serde_json::to_string(&info).unwrap();
    assert!(json.contains("\"present\":true") && json.contains("\"revision\""));
}

#[test]
fn iso_time_and_condition_paths() {
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    assert_eq!(super::masterlist::iso_utc(t), "2023-11-14T22:13:20Z");
    let mut refs = Vec::new();
    view::extract(
        r#"(file("A.esp") or many_active("x.*\.esp")) and not checksum("SKSE/Plugins/b.dll", 0A1B) and version("../SkyrimSE.exe", "1.6", >=) and many("Patch.*\.esp")"#,
        &mut refs,
    );
    assert_eq!(
        refs,
        [
            PathRef { func: Func::File, path: "A.esp".into() },
            PathRef { func: Func::ManyActive, path: r"x.*\.esp".into() },
            PathRef { func: Func::Checksum, path: "SKSE/Plugins/b.dll".into() },
            PathRef { func: Func::Version, path: "../SkyrimSE.exe".into() },
            PathRef { func: Func::Many, path: r"Patch.*\.esp".into() },
        ]
    );
}

#[test]
fn condition_view_mirrors_winning_copies() {
    use doryx_core::vfs::{Origin, OriginKind};
    let f = Fixture::new(&[], &[], &[], &[]);
    let o = |name: &str, kind| Origin {
        name: name.into(),
        kind,
        path: f.root.join(name),
        mod_priority: None,
    };
    f.write("Data/Base.esm", tes4(ESM, &[]));
    f.write("low/SKSE/Plugins/x.dll", "low");
    f.write("high/skse/plugins/X.DLL", "high!");
    f.write("high/Patch1.esp", tes4(ESP, &[]));
    f.write("low/Patch2.esp", tes4(ESM, &[]));
    f.write("low/big.bsa", "");
    let origins = [o("Data", OriginKind::GameData), o("low", OriginKind::Mod), o("high", OriginKind::Mod)];
    let refs = [
        PathRef { func: Func::Checksum, path: "SKSE/Plugins/x.dll".into() },
        PathRef { func: Func::IsMaster, path: "Patch2.esp".into() },
        PathRef { func: Func::Many, path: r"Patch.*\.esp".into() },
        PathRef { func: Func::File, path: "Base.esm".into() },
        PathRef { func: Func::File, path: "missing.esp".into() },
        PathRef { func: Func::Version, path: "../SkyrimSE.exe".into() },
        PathRef { func: Func::ManyActive, path: r"Act.*\.esp".into() },
    ];
    f.write("high/Active1.esp", tes4(ESP, &[]));
    let active = [
        ("Active1.esp".to_owned(), f.root.join("high/Active1.esp")),
        ("Other.esp".to_owned(), f.root.join("high/Other.esp")),
    ];
    let overlay = f.root.join("view");
    let v = view::build(&origins, &Default::default(), &refs, &HashSet::new(), &active, &overlay).unwrap();
    assert_eq!(v.data_paths, std::slice::from_ref(&overlay));
    // content check: the winning copy (high) is copied
    assert_eq!(std::fs::read(overlay.join("skse/plugins/X.DLL")).unwrap(), b"high!");
    // plugins: header copies (is_master needs the flags)
    assert_eq!(std::fs::read(overlay.join("Patch2.esp")).unwrap(), tes4(ESM, &[]));
    assert!(overlay.join("Patch1.esp").is_file() && overlay.join("Base.esm").is_file());
    assert!(!overlay.join("missing.esp").exists() && !overlay.join("big.bsa").exists());
    // enabled plugins named by many_active(): header copies for libloadorder
    assert_eq!(std::fs::read(overlay.join("Active1.esp")).unwrap(), tes4(ESP, &[]));
    assert!(!overlay.join("Other.esp").exists());
}

/// Real build, read-only. Downloads the masterlist into the dev data folder when missing.
/// `cargo test -p doryx-sort --release --no-default-features --features plugins -- --ignored --nocapture real_build`
/// Set `DXMOD_LOOT_STYLE=1` to also run the full LOOT sort.
#[test]
#[ignore = "needs D:\\TrueAE\\TRUEAE_V54_EXT (read-only) and network for the masterlist"]
fn real_build() {
    use std::time::Instant;
    let inst = Instance::open(r"D:\TrueAE\TRUEAE_V54_EXT").unwrap();
    let prof = inst.load_profile(Some("V5.4 NO-LORE")).unwrap();
    let list = PluginList::load(&inst, &prof, None);
    let loot = Path::new(r"D:\DORYX-ModManager\target\debug\dxmod-data\loot");
    if !masterlist_info(loot).present || std::env::var_os("DXMOD_UPDATE_MASTERLIST").is_some() {
        let t = Instant::now();
        let info = update_masterlist(loot).unwrap();
        eprintln!("masterlist updated in {:.1} s: {info:?}", t.elapsed().as_secs_f64());
    }
    eprintln!("masterlist: {:?}", masterlist_info(loot));
    eprintln!(
        "plugins: {} total, {} active ({} full + {} light), locks {}",
        list.plugins.len(),
        list.counts.active,
        list.counts.active_full,
        list.counts.active_light,
        list.locks.len()
    );
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: loot };
    let mem = || doryx_core::platform::process_memory().map(|(ws, peak, _)| (ws >> 20, peak >> 20));
    let summarize = |label: &str, out: &crate::EngineOutput, secs: f64| {
        let count = |c| out.moves.iter().filter(|m| m.confidence == c).count();
        eprintln!(
            "== {label}: {secs:.2} s, {} moves (high {}, medium {}, low {}), {} warnings, {} rules, mem (ws, peak) MiB {:?}",
            out.moves.len(),
            count(Confidence::High),
            count(Confidence::Medium),
            count(Confidence::Low),
            out.warnings.len(),
            out.rules_used,
            mem()
        );
        for w in out.warnings.iter().take(40) {
            eprintln!("  warn {:?}/{:?}: {}", w.kind, w.severity, w.text);
        }
        for m in out.moves.iter().take(40) {
            eprintln!(
                "  move {} {} -> {} after {:?} [{:?}] {}",
                m.name, m.from_index, m.to_index, m.after, m.confidence, m.reason
            );
        }
    };
    let clock = Instant::now();
    let progress = |f: f32, s: &str| {
        eprintln!("  [{:>3.0}%] {:>7.2} s  {s}", f * 100.0, clock.elapsed().as_secs_f64())
    };
    let t = Instant::now();
    let out = preview(&ctx, PluginStyle::Fix, &progress).unwrap();
    summarize("fix", &out, t.elapsed().as_secs_f64());
    // The result must apply cleanly.
    let names: Vec<String> = list.plugins.iter().map(|p| p.name.clone()).collect();
    crate::order::apply_moves(&names, &out.moves).unwrap();
    // Auto mode: pretend the last three plugins (after Occlusion.esp) were just installed.
    let new: Vec<String> = names.iter().rev().take(3).cloned().collect();
    let t = Instant::now();
    let out = place_new(&ctx, &new, &|_, _| {}).unwrap();
    summarize("place_new (last 3 plugins)", &out, t.elapsed().as_secs_f64());
    assert!(out.moves.iter().all(|m| new.contains(&m.name)));
    if std::env::var_os("DXMOD_LOOT_STYLE").is_some() {
        let t = Instant::now();
        let out = preview(&ctx, PluginStyle::Loot, &progress).unwrap();
        summarize("loot", &out, t.elapsed().as_secs_f64());
        crate::order::apply_moves(&names, &out.moves).unwrap();
    }
}

/// Real build: the condition view must give the same results as passing every mod folder to
/// LOOT (except regex conditions, where LOOT's interpreter stops at the first folder lacking the
/// directory). Read-only; needs the masterlist downloaded by `real_build`.
#[test]
#[ignore = "needs D:\\TrueAE\\TRUEAE_V54_EXT (read-only) and the downloaded masterlist"]
fn real_build_conditions() {
    use std::time::Instant;
    let inst = Instance::open(r"D:\TrueAE\TRUEAE_V54_EXT").unwrap();
    let prof = inst.load_profile(Some("V5.4 NO-LORE")).unwrap();
    let list = PluginList::load(&inst, &prof, None);
    let loot = Path::new(r"D:\DORYX-ModManager\target\debug\dxmod-data\loot");
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: loot };
    let items = super::items::Items::new(&list);
    let active = items.active_indices();

    let eval_all = |s: &mut super::loot::Session, conds: &[String]| -> Vec<bool> {
        conds.iter().map(|c| s.evaluate(c, "-")).collect()
    };
    let t = Instant::now();
    let mut s = super::loot::Session::open(&ctx, &items, &|_| {}).unwrap();
    let conds = s.all_conditions(&items, &active);
    let refs = s.prepare_view(&ctx, &conds, &HashSet::new()).unwrap();
    s.load(&ctx, &active, false, &|_, _| {});
    let view_stats = s.view.clone();
    let t_eval = Instant::now();
    let a = eval_all(&mut s, &conds);
    eprintln!(
        "view: {} conditions ({} path refs), setup+headers {:.2} s, eval {:.2} s, {:?}",
        conds.len(),
        refs.len(),
        t_eval.duration_since(t).as_secs_f64(),
        t_eval.elapsed().as_secs_f64(),
        view_stats
    );
    drop(s);

    let t = Instant::now();
    let mut s = super::loot::Session::open(&ctx, &items, &|_| {}).unwrap();
    s.use_all_origins(&ctx);
    s.load(&ctx, &active, false, &|_, _| {});
    let t_eval = Instant::now();
    let b = eval_all(&mut s, &conds);
    eprintln!(
        "all origins: setup+headers {:.2} s, eval {:.2} s",
        t_eval.duration_since(t).as_secs_f64(),
        t_eval.elapsed().as_secs_f64()
    );
    let trues = a.iter().filter(|&&x| x).count();
    eprintln!("true: view {trues}, all origins {}", b.iter().filter(|&&x| x).count());
    let mut differ = 0;
    for ((c, x), y) in conds.iter().zip(&a).zip(&b) {
        if x != y {
            differ += 1;
            eprintln!("  differ: view={x} all={y}: {c}");
        }
    }
    let regex_only = conds
        .iter()
        .zip(a.iter().zip(&b))
        .filter(|(_, (x, y))| x != y)
        .all(|(c, _)| c.contains("many(") || c.contains("\\") || c.contains(".*"));
    assert!(regex_only, "{differ} non-regex conditions differ");
}
