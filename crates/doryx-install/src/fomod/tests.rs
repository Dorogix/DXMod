//! Wizard tests with hand-written ModuleConfig.xml fixtures in temp folders, plus an ignored
//! real-archive check (`DXMOD_FOMOD_REAL`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::source::DirSource;

// ---- helpers -------------------------------------------------------------------------------

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("dxmod-fomod-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// Writes `fomod/ModuleConfig.xml` (UTF-8) and data files (content = their path) under `prefix`.
fn fixture(prefix: &str, xml: &str, files: &[&str]) -> (TempDir, DirSource) {
    let t = TempDir::new("fx");
    write(&t.0, &format!("{prefix}fomod/ModuleConfig.xml"), xml.as_bytes());
    for f in files {
        write(&t.0, &format!("{prefix}{f}"), f.as_bytes());
    }
    let src = DirSource::open(&t.0).unwrap();
    (t, src)
}

#[derive(Default)]
struct Env {
    files: HashMap<String, FileState>,
    game: Option<String>,
    skse: Option<String>,
}

impl Env {
    fn game(v: &str) -> Env {
        Env { game: Some(v.into()), ..Env::default() }
    }
    fn with(mut self, file: &str, state: FileState) -> Env {
        self.files.insert(key(file), state);
        self
    }
}

impl FomodEnv for Env {
    fn file_state(&self, path: &str) -> FileState {
        self.files.get(&key(path)).copied().unwrap_or(FileState::Missing)
    }
    fn game_version(&self) -> Option<String> {
        self.game.clone()
    }
    fn script_extender_version(&self) -> Option<String> {
        self.skse.clone()
    }
}

fn config(body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<config xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xsi:noNamespaceSchemaLocation=\"http://qconsulting.ca/fo3/ModConfig5.0.xsd\">\n\
         <moduleName>Test Mod</moduleName>\n{body}\n</config>"
    )
}

/// `<plugin>` with a fixed type and the given `<files>` content.
fn plug(name: &str, ty: &str, files: &str) -> String {
    format!(
        "<plugin name=\"{name}\"><description>{name} desc</description><files>{files}</files>\
         <typeDescriptor><type name=\"{ty}\"/></typeDescriptor></plugin>"
    )
}

fn group(name: &str, ty: &str, plugins: &[String]) -> String {
    format!("<group name=\"{name}\" type=\"{ty}\"><plugins order=\"Explicit\">{}</plugins></group>", plugins.concat())
}

fn step(name: &str, visible: &str, groups: &[String]) -> String {
    format!(
        "<installStep name=\"{name}\">{visible}<optionalFileGroups order=\"Explicit\">{}</optionalFileGroups></installStep>",
        groups.concat()
    )
}

fn steps(steps: &[String]) -> String {
    format!("<installSteps order=\"Explicit\">{}</installSteps>", steps.concat())
}

fn esp(name: &str) -> String {
    format!("<file source=\"{name}\"/>")
}

fn sel(pairs: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
    pairs.iter().map(|(g, o)| (g.to_string(), o.iter().map(|s| s.to_string()).collect())).collect()
}

fn none() -> HashMap<String, Vec<String>> {
    HashMap::new()
}

/// Selected option names per group of the current step.
fn shown(w: &Wizard) -> Vec<(String, Vec<String>)> {
    let s = w.current().expect("a step");
    s.groups
        .iter()
        .map(|g| (g.name.clone(), g.options.iter().filter(|o| o.selected).map(|o| o.name.clone()).collect()))
        .collect()
}

fn opt<'a>(s: &'a StepView, name: &str) -> &'a OptionView {
    s.groups.iter().flat_map(|g| &g.options).find(|o| o.name == name).expect(name)
}

/// Destinations of the resolved plan, sorted.
fn dests(p: &InstallPlan) -> Vec<String> {
    let mut v: Vec<String> = p.resolved().into_iter().map(|f| f.dest.clone()).collect();
    v.sort();
    v
}

fn finish(w: &mut Wizard, env: &Env) {
    for _ in 0..64 {
        if w.is_done() {
            return;
        }
        w.next(&none(), env).unwrap();
    }
    panic!("wizard did not finish");
}

// ---- group types ---------------------------------------------------------------------------

#[test]
fn group_types_defaults_and_validation() {
    let xml = config(&steps(&[step(
        "Main",
        "",
        &[
            group("Exactly", "SelectExactlyOne", &[plug("A", "Optional", &esp("a.esp")), plug("B", "Optional", &esp("b.esp")), plug("C", "Optional", &esp("c.esp"))]),
            group("AtMost", "SelectAtMostOne", &[plug("D", "Optional", &esp("d.esp")), plug("E", "Optional", &esp("e.esp"))]),
            group("AtLeast", "SelectAtLeastOne", &[plug("F", "Optional", &esp("f.esp")), plug("G", "Optional", &esp("g.esp"))]),
            group("All", "SelectAll", &[plug("H", "Optional", &esp("h.esp")), plug("I", "Optional", &esp("i.esp"))]),
            group("Any", "SelectAny", &[plug("J", "Recommended", &esp("j.esp")), plug("K", "Optional", &esp("k.esp"))]),
        ],
    )]));
    let (_t, src) = fixture("", &xml, &["a.esp", "b.esp", "c.esp", "d.esp", "e.esp", "f.esp", "g.esp", "h.esp", "i.esp", "j.esp", "k.esp"]);
    let env = Env::game("1.6.1170.0");
    let mut w = Wizard::open(&src, &env).unwrap();
    let s = w.current().unwrap();
    assert_eq!(s.index, 0);
    assert!(!s.can_back && s.is_last);
    let kinds: Vec<GroupType> = s.groups.iter().map(|g| g.kind).collect();
    assert_eq!(
        kinds,
        [GroupType::SelectExactlyOne, GroupType::SelectAtMostOne, GroupType::SelectAtLeastOne, GroupType::SelectAll, GroupType::SelectAny]
    );
    assert_eq!(s.groups[0].id, "s0g0");
    assert_eq!(s.groups[0].options[1].id, "s0g0o1");
    // Defaults: first usable of "exactly one", nothing for "at most one", first of "at least
    // one", everything (locked) for "all", recommended for "any".
    let names: Vec<Vec<String>> = shown(&w).into_iter().map(|(_, o)| o).collect();
    assert_eq!(names, [vec!["A"], vec![], vec!["F"], vec!["H", "I"], vec!["J"]]);
    assert!(opt(&s, "H").disabled && opt(&s, "I").disabled);
    assert!(!opt(&s, "A").disabled && !opt(&s, "J").disabled);

    // Validation (nothing changes on error).
    let err = w.next(&sel(&[("s0g0", &[])]), &env).unwrap_err();
    assert!(err.contains("ровно один") && err.contains("Exactly"), "{err}");
    assert!(w.next(&sel(&[("s0g0", &["s0g0o0", "s0g0o1"])]), &env).unwrap_err().contains("ровно один"));
    assert!(w.next(&sel(&[("s0g1", &["s0g1o0", "s0g1o1"])]), &env).unwrap_err().contains("не больше одного"));
    assert!(w.next(&sel(&[("s0g2", &[])]), &env).unwrap_err().contains("хотя бы один"));
    assert!(w.next(&sel(&[("s9g9", &[])]), &env).unwrap_err().contains("Неизвестная группа"));
    assert!(w.next(&sel(&[("s0g0", &["s0g1o0"])]), &env).unwrap_err().contains("Неизвестный вариант"));
    assert!(!w.is_done());

    // Valid: "all" ignores what was sent, "any" may be empty.
    w.next(&sel(&[("s0g0", &["s0g0o1"]), ("s0g1", &[]), ("s0g2", &["s0g2o0", "s0g2o1"]), ("s0g3", &[]), ("s0g4", &[])]), &env)
        .unwrap();
    assert!(w.is_done() && w.current().is_none());
    assert_eq!(dests(&w.plan(&env)), ["b.esp", "f.esp", "g.esp", "h.esp", "i.esp"]);
    let summary = w.summary();
    assert_eq!(summary.choices.len(), 5);
    assert_eq!(summary.choices[0], Choice { step: "Main".into(), group: "Exactly".into(), options: vec!["B".into()] });
    assert!(w.next(&none(), &env).is_err());
}

#[test]
fn single_option_groups_follow_mo2() {
    let xml = config(&steps(&[step(
        "S",
        "",
        &[
            group("One", "SelectExactlyOne", &[plug("Only", "Optional", &esp("a.esp"))]),
            group("Least", "SelectAtLeastOne", &[plug("Only2", "Optional", &esp("b.esp"))]),
            group("Most", "SelectAtMostOne", &[plug("Only3", "Optional", &esp("c.esp"))]),
        ],
    )]));
    let (_t, src) = fixture("", &xml, &["a.esp", "b.esp", "c.esp"]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    let s = w.current().unwrap();
    let kinds: Vec<GroupType> = s.groups.iter().map(|g| g.kind).collect();
    assert_eq!(kinds, [GroupType::SelectAll, GroupType::SelectAll, GroupType::SelectAny]);
    w.next(&none(), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["a.esp", "b.esp"]);
}

// ---- required / notUsable ------------------------------------------------------------------

#[test]
fn required_and_not_usable() {
    let xml = config(&steps(&[step(
        "S",
        "",
        &[
            group(
                "Radio",
                "SelectExactlyOne",
                &[plug("R1", "Optional", &esp("r1.esp")), plug("R2", "Required", &esp("r2.esp")), plug("R3", "Recommended", &esp("r3.esp"))],
            ),
            group(
                "Checks",
                "SelectAny",
                &[plug("C1", "Required", &esp("c1.esp")), plug("C2", "NotUsable", &esp("c2.esp")), plug("C3", "CouldBeUsable", &esp("c3.esp"))],
            ),
            group("Dead", "SelectExactlyOne", &[plug("D1", "NotUsable", &esp("d1.esp")), plug("D2", "NotUsable", &esp("d2.esp"))]),
            group("Fallback", "SelectExactlyOne", &[plug("F1", "NotUsable", &esp("f1.esp")), plug("F2", "CouldBeUsable", &esp("f2.esp"))]),
        ],
    )]));
    let (_t, src) =
        fixture("", &xml, &["r1.esp", "r2.esp", "r3.esp", "c1.esp", "c2.esp", "c3.esp", "d1.esp", "d2.esp", "f1.esp", "f2.esp"]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    let s = w.current().unwrap();
    // A required option in a radio group locks the whole group (MO2).
    assert!(s.groups[0].options.iter().all(|o| o.disabled));
    assert_eq!(shown(&w)[0].1, ["R2"]);
    // In a checkbox group only the required / not usable options are locked.
    assert!(opt(&s, "C1").selected && opt(&s, "C1").disabled);
    assert!(!opt(&s, "C2").selected && opt(&s, "C2").disabled);
    assert!(!opt(&s, "C3").selected && !opt(&s, "C3").disabled);
    assert_eq!(opt(&s, "C3").kind, OptionType::CouldBeUsable);
    // Nothing usable: nothing preselected, and an empty answer is accepted.
    assert_eq!(shown(&w)[2].1, Vec::<String>::new());
    // "Could be usable" is the last resort default.
    assert_eq!(shown(&w)[3].1, ["F2"]);

    let err = w.next(&sel(&[("s0g1", &["s0g1o1"])]), &env).unwrap_err();
    assert!(err.contains("C2") && err.contains("недоступен"), "{err}");
    assert!(w.next(&sel(&[("s0g2", &["s0g2o0"])]), &env).unwrap_err().contains("D1"));
    // Trying to pick another radio option is overridden by the required one; C1 is re-added.
    w.next(&sel(&[("s0g0", &["s0g0o0"]), ("s0g1", &["s0g1o2"]), ("s0g2", &[])]), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["c1.esp", "c3.esp", "f2.esp", "r2.esp"]);
}

// ---- dependency types and flags ------------------------------------------------------------

fn dep_type(name: &str, default: &str, patterns: &[(&str, &str)], file: &str, flags: &str) -> String {
    let pats: String =
        patterns.iter().map(|(deps, ty)| format!("<pattern><dependencies>{deps}</dependencies><type name=\"{ty}\"/></pattern>")).collect();
    format!(
        "<plugin name=\"{name}\"><description/>{flags}<files><file source=\"{file}\"/></files><typeDescriptor><dependencyType>\
         <defaultType name=\"{default}\"/><patterns>{pats}</patterns></dependencyType></typeDescriptor></plugin>"
    )
}

#[test]
fn dependency_type_patterns() {
    let skyui_active = "<fileDependency file=\"SkyUI_SE.esp\" state=\"Active\"/>";
    let skyui_inactive = "<fileDependency file=\"SkyUI_SE.esp\" state=\"Inactive\"/>";
    let xml = config(&steps(&[
        step(
            "One",
            "",
            &[group(
                "Opts",
                "SelectAny",
                &[
                    dep_type("Needs SkyUI", "NotUsable", &[(skyui_active, "Recommended"), (skyui_inactive, "CouldBeUsable")], "ui.esp", ""),
                    dep_type("AE only", "NotUsable", &[("<gameDependency version=\"1.6.0\"/>", "Optional")], "ae.esp", ""),
                    format!(
                        "<plugin name=\"Sets flag\"><description/><conditionFlags><flag name=\"X\">on</flag></conditionFlags>\
                         <files>{}</files><typeDescriptor><type name=\"Optional\"/></typeDescriptor></plugin>",
                        esp("flag.esp")
                    ),
                ],
            )],
        ),
        step(
            "Two",
            "",
            &[group(
                "More",
                "SelectAny",
                &[
                    dep_type("Flagged", "Optional", &[("<flagDependency flag=\"X\" value=\"on\"/>", "Recommended")], "f.esp", ""),
                    dep_type(
                        "Unflagged",
                        "Optional",
                        &[("<flagDependency flag=\"X\" value=\"\"/>", "Recommended")],
                        "u.esp",
                        "",
                    ),
                ],
            )],
        ),
    ]));
    let files = ["ui.esp", "ae.esp", "flag.esp", "f.esp", "u.esp"];
    let (_t, src) = fixture("", &xml, &files);
    let types = |w: &Wizard| -> Vec<OptionType> { w.current().unwrap().groups[0].options.iter().map(|o| o.kind).collect() };

    let env = Env::game("1.6.1170.0").with("skyui_se.ESP", FileState::Active);
    let w = Wizard::open(&src, &env).unwrap();
    assert_eq!(types(&w), [OptionType::Recommended, OptionType::Optional, OptionType::Optional]);
    assert_eq!(shown(&w)[0].1, ["Needs SkyUI"]);

    let env2 = Env::game("1.5.97.0").with("SkyUI_SE.esp", FileState::Inactive);
    let w = Wizard::open(&src, &env2).unwrap();
    assert_eq!(types(&w), [OptionType::CouldBeUsable, OptionType::NotUsable, OptionType::Optional]);
    assert!(shown(&w)[0].1.is_empty());

    let env3 = Env::game("1.5.97.0");
    let mut w = Wizard::open(&src, &env3).unwrap();
    assert_eq!(types(&w), [OptionType::NotUsable, OptionType::NotUsable, OptionType::Optional]);
    // Flag set on step one changes the types on step two.
    w.next(&sel(&[("s0g0", &["s0g0o2"])]), &env3).unwrap();
    assert_eq!(types(&w), [OptionType::Recommended, OptionType::Optional]);
    assert_eq!(shown(&w)[0].1, ["Flagged"]);
    w.back().unwrap();
    w.next(&sel(&[("s0g0", &[])]), &env3).unwrap();
    assert_eq!(types(&w), [OptionType::Optional, OptionType::Recommended]);
    assert_eq!(shown(&w)[0].1, ["Unflagged"]);
}

fn flag_plugin(name: &str, ty: &str, flags: &[(&str, &str)], file: &str) -> String {
    let fl: String = flags.iter().map(|(n, v)| format!("<flag name=\"{n}\">{v}</flag>")).collect();
    format!(
        "<plugin name=\"{name}\"><description/><conditionFlags>{fl}</conditionFlags><files>{}</files>\
         <typeDescriptor><type name=\"{ty}\"/></typeDescriptor></plugin>",
        esp(file)
    )
}

#[test]
fn flags_across_steps_back_and_changed_choice() {
    let xml = config(&format!(
        "{}<conditionalFileInstalls><patterns>\
         <pattern><dependencies><flagDependency flag=\"Extra\" value=\"glow\"/></dependencies><files>{}</files></pattern>\
         <pattern><dependencies><flagDependency flag=\"Style\" value=\"dark\"/></dependencies><files>{}</files></pattern>\
         <pattern><dependencies operator=\"And\"><flagDependency flag=\"Style\" value=\"light\"/><flagDependency flag=\"Extra\" value=\"\"/></dependencies><files>{}</files></pattern>\
         </patterns></conditionalFileInstalls>",
        steps(&[
            step(
                "1 Choose",
                "",
                &[group(
                    "Style",
                    "SelectExactlyOne",
                    &[flag_plugin("Light", "Optional", &[("Style", "light")], "light.esp"), flag_plugin("Dark", "Optional", &[("Style", "dark")], "dark.esp")],
                )],
            ),
            step(
                "2 Light extras",
                "<visible><flagDependency flag=\"Style\" value=\"light\"/></visible>",
                &[group("Extras", "SelectAny", &[flag_plugin("Glow", "Recommended", &[("Extra", "glow")], "glow.esp")])],
            ),
            step(
                "3 Dark extras",
                "<visible><flagDependency flag=\"Style\" value=\"dark\"/></visible>",
                &[group("Extras", "SelectAny", &[flag_plugin("Shadow", "Recommended", &[], "shadow.esp")])],
            ),
            step(
                "4 Final",
                "<visible operator=\"Or\"><flagDependency flag=\"Extra\" value=\"glow\"/><flagDependency flag=\"Style\" value=\"dark\"/></visible>",
                &[group("Fin", "SelectAll", &[flag_plugin("Fin", "Optional", &[], "fin.esp"), flag_plugin("Fin2", "Optional", &[], "fin2.esp")])],
            ),
        ]),
        esp("glow_patch.esp"),
        esp("dark_patch.esp"),
        esp("plain_light.esp"),
    ));
    let files = ["light.esp", "dark.esp", "glow.esp", "shadow.esp", "fin.esp", "fin2.esp", "glow_patch.esp", "dark_patch.esp", "plain_light.esp"];
    let (_t, src) = fixture("", &xml, &files);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    assert_eq!(w.current().unwrap().name, "1 Choose");
    assert_eq!(shown(&w)[0].1, ["Light"]);
    assert!(!w.current().unwrap().is_last);

    // Light -> "2 Light extras" (Glow recommended); untick Glow -> no step 4.
    w.next(&none(), &env).unwrap();
    let s = w.current().unwrap();
    assert_eq!((s.name.as_str(), s.index, s.can_back), ("2 Light extras", 1, true));
    assert!(!s.is_last); // with Glow ticked, step 4 follows
    w.next(&sel(&[("s1g0", &[])]), &env).unwrap();
    assert!(w.is_done());
    assert_eq!(dests(&w.plan(&env)), ["light.esp", "plain_light.esp"]);

    // Back from the summary: the submitted (empty) choice is restored.
    w.back().unwrap();
    assert_eq!(w.current().unwrap().name, "2 Light extras");
    assert!(shown(&w)[0].1.is_empty());
    assert!(w.current().unwrap().is_last);
    w.back().unwrap();
    assert_eq!(shown(&w)[0].1, ["Light"]);
    assert!(w.back().unwrap_err().contains("первый шаг"));

    // Dark: step 2 is skipped, step 3 and 4 shown; no Light flags remain.
    w.next(&sel(&[("s0g0", &["s0g0o1"])]), &env).unwrap();
    assert_eq!(w.current().unwrap().name, "3 Dark extras");
    w.next(&none(), &env).unwrap();
    assert_eq!(w.current().unwrap().name, "4 Final");
    assert_eq!(w.current().unwrap().index, 2);
    w.next(&none(), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["dark.esp", "dark_patch.esp", "fin.esp", "fin2.esp", "shadow.esp"]);
    let steps_seen: Vec<String> = w.summary().choices.into_iter().map(|c| c.step).collect();
    assert_eq!(steps_seen, ["1 Choose", "3 Dark extras", "4 Final"]);

    // Back to the start, Light again: step 2 remembers the unticked Glow; tick it now.
    w.back().unwrap();
    w.back().unwrap();
    w.back().unwrap();
    assert_eq!(shown(&w)[0].1, ["Dark"]);
    w.next(&sel(&[("s0g0", &["s0g0o0"])]), &env).unwrap();
    assert_eq!(w.current().unwrap().name, "2 Light extras");
    assert!(shown(&w)[0].1.is_empty());
    w.next(&sel(&[("s1g0", &["s1g0o0"])]), &env).unwrap();
    assert_eq!(w.current().unwrap().name, "4 Final");
    w.next(&none(), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["fin.esp", "fin2.esp", "glow.esp", "glow_patch.esp", "light.esp"]);
}

#[test]
fn latest_step_wins_for_a_flag() {
    let xml = config(&format!(
        "{}<conditionalFileInstalls><patterns>\
         <pattern><dependencies><flagDependency flag=\"F\" value=\"2\"/></dependencies><files>{}</files></pattern>\
         <pattern><dependencies><flagDependency flag=\"F\" value=\"1\"/></dependencies><files>{}</files></pattern>\
         </patterns></conditionalFileInstalls>",
        steps(&[
            step("A", "", &[group("g", "SelectAll", &[flag_plugin("one", "Optional", &[("F", "1")], "x.esp")])]),
            step("B", "", &[group("g", "SelectAny", &[flag_plugin("two", "Optional", &[("F", "2")], "y.esp")])]),
        ]),
        esp("two.esp"),
        esp("one.esp")
    ));
    let (_t, src) = fixture("", &xml, &["x.esp", "y.esp", "one.esp", "two.esp"]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    w.next(&none(), &env).unwrap();
    w.next(&sel(&[("s1g0", &["s1g0o0"])]), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["two.esp", "x.esp", "y.esp"]);
    w.back().unwrap();
    w.next(&sel(&[("s1g0", &[])]), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["one.esp", "x.esp"]);
}

/// MO2 `testCondition(maxIndex, flag, value)`: the latest visible step that sets the flag
/// decides (not "any earlier selection"), inside a step the first checked option in display
/// order; a later step's visibility and the conditional installs see the same value.
#[test]
fn conflicting_flags_follow_mo2() {
    let xml = config(&format!(
        "{}<conditionalFileInstalls><patterns>\
         <pattern><dependencies><flagDependency flag=\"Body\" value=\"cbbe\"/></dependencies><files>{}</files></pattern>\
         <pattern><dependencies><flagDependency flag=\"Body\" value=\"unp\"/></dependencies><files>{}</files></pattern>\
         <pattern><dependencies><flagDependency flag=\"Body\" value=\"3ba\"/></dependencies><files>{}</files></pattern>\
         </patterns></conditionalFileInstalls>",
        steps(&[
            step("1", "", &[group("g", "SelectAll", &[flag_plugin("Base", "Optional", &[("Body", "cbbe")], "base.esp")])]),
            // Two options of one step set conflicting values: the first in display order wins.
            step(
                "2",
                "",
                &[group(
                    "g",
                    "SelectAny",
                    &[flag_plugin("UNP", "Optional", &[("Body", "unp")], "unp.esp"), flag_plugin("3BA", "Optional", &[("Body", "3ba")], "3ba.esp")],
                )],
            ),
            step("3 only for CBBE", "<visible><flagDependency flag=\"Body\" value=\"cbbe\"/></visible>", &[group("g", "SelectAll", &[plug("c", "Optional", &esp("c.esp"))])]),
            step("4 only for UNP", "<visible><flagDependency flag=\"Body\" value=\"unp\"/></visible>", &[group("g", "SelectAll", &[plug("u", "Optional", &esp("u.esp"))])]),
        ]),
        esp("cbbe_patch.esp"),
        esp("unp_patch.esp"),
        esp("3ba_patch.esp"),
    ));
    let files = ["base.esp", "unp.esp", "3ba.esp", "c.esp", "u.esp", "cbbe_patch.esp", "unp_patch.esp", "3ba_patch.esp"];
    let (_t, src) = fixture("", &xml, &files);
    let env = Env::game("1.6.1170.0");
    let walk = |second: &[&str]| -> (Vec<String>, Vec<String>) {
        let mut w = Wizard::open(&src, &env).unwrap();
        w.next(&none(), &env).unwrap();
        w.next(&sel(&[("s1g0", second)]), &env).unwrap();
        let mut seen = Vec::new();
        while let Some(s) = w.current() {
            seen.push(s.name);
            w.next(&none(), &env).unwrap();
        }
        (seen, dests(&w.plan(&env)))
    };
    // Step 2 sets nothing: step 1's value stands.
    let (seen, plan) = walk(&[]);
    assert_eq!(seen, ["3 only for CBBE"]);
    assert_eq!(plan, ["base.esp", "c.esp", "cbbe_patch.esp"]);
    // Step 2 sets "unp": the earlier "cbbe" no longer counts ("any earlier selection" would
    // also install cbbe_patch.esp and show step 3).
    let (seen, plan) = walk(&["s1g0o0"]);
    assert_eq!(seen, ["4 only for UNP"]);
    assert_eq!(plan, ["base.esp", "u.esp", "unp.esp", "unp_patch.esp"]);
    // Both options of step 2: the first in display order (UNP) decides, not the last.
    let (seen, plan) = walk(&["s1g0o0", "s1g0o1"]);
    assert_eq!(seen, ["4 only for UNP"]);
    assert_eq!(plan, ["3ba.esp", "base.esp", "u.esp", "unp.esp", "unp_patch.esp"]);
}

// ---- visibility by file / game / script extender ----------------------------------------

#[test]
fn visible_steps_by_file_game_and_script_extender() {
    let all = |n: &str, f: &str| group(n, "SelectAll", &[plug(n, "Optional", &esp(f))]);
    let xml = config(&steps(&[
        step("A", "<visible><fileDependency file=\"Patch.esp\" state=\"Active\"/></visible>", &[all("a", "a.esp")]),
        step("B", "<visible><gameDependency version=\"1.6.0.0\"/></visible>", &[all("b", "b.esp")]),
        step(
            "C",
            "<visible operator=\"And\"><fileDependency file=\"Gone.esp\" state=\"Missing\"/>\
             <dependencies operator=\"Or\"><foseDependency version=\"2.2.0\"/><fommDependency version=\"99\"/></dependencies></visible>",
            &[all("c", "c.esp")],
        ),
        step("D", "<visible><fileDependency file=\"SKSE\\Plugins\\x.dll\" state=\"Inactive\"/></visible>", &[all("d", "d.esp")]),
    ]));
    let (_t, src) = fixture("", &xml, &["a.esp", "b.esp", "c.esp", "d.esp"]);
    let walk = |env: &Env| -> Vec<String> {
        let mut w = Wizard::open(&src, env).unwrap();
        let mut seen = Vec::new();
        while let Some(s) = w.current() {
            seen.push(s.name);
            w.next(&none(), env).unwrap();
        }
        seen
    };
    let mut env = Env::game("1.5.97.0").with("patch.esp", FileState::Active);
    env.skse = Some("2.2.6".into());
    assert_eq!(walk(&env), ["A", "C"]);
    let env_gone = Env::game("1.5.97.0").with("patch.esp", FileState::Active).with("Gone.esp", FileState::Active);
    assert_eq!(walk(&env_gone), ["A"]);
    let env2 = Env::game("1.6.1170.0").with("Patch.esp", FileState::Inactive).with("skse/plugins/X.DLL", FileState::Inactive);
    assert_eq!(walk(&env2), ["B", "C", "D"]);
    let env3 = Env { files: HashMap::from([(key("gone.esp"), FileState::Active)]), ..Env::game("1.5.97.0") };
    // Nothing visible: done at once, only required/conditional files, no step.
    let w = Wizard::open(&src, &env3).unwrap();
    assert!(w.is_done() && w.current().is_none());
    assert!(w.summary().choices.is_empty());
    assert!(w.plan(&env3).files.is_empty());
}

#[test]
fn script_extender_condition() {
    let xml = config(&steps(&[
        step("S1", "<visible><foseDependency version=\"2.2.3\"/></visible>", &[group("g", "SelectAll", &[plug("p", "Optional", &esp("p.esp"))])]),
        step("S2", "", &[group("g", "SelectAll", &[plug("q", "Optional", &esp("q.esp"))])]),
    ]));
    let (_t, src) = fixture("", &xml, &["p.esp", "q.esp"]);
    let mut env = Env::game("1.6.1170.0");
    assert_eq!(Wizard::open(&src, &env).unwrap().current().unwrap().name, "S2");
    env.skse = Some("2.2.6".into());
    assert_eq!(Wizard::open(&src, &env).unwrap().current().unwrap().name, "S1");
    env.skse = Some("2.2.1".into());
    assert_eq!(Wizard::open(&src, &env).unwrap().current().unwrap().name, "S2");
}

/// An unknown game version satisfies every `gameDependency` (module dependencies, visible
/// steps, option types, conditional installs) and the session warns about it.
#[test]
fn unknown_game_version_is_satisfied_with_a_warning() {
    let xml = config(&format!(
        "<moduleDependencies><gameDependency version=\"1.6.0\"/></moduleDependencies>{}\
         <conditionalFileInstalls><patterns><pattern><dependencies><gameDependency version=\"1.6.640\"/></dependencies>\
         <files>{}</files></pattern></patterns></conditionalFileInstalls>",
        steps(&[step(
            "AE",
            "<visible><gameDependency version=\"1.6.0.0\"/></visible>",
            &[group("g", "SelectAny", &[dep_type("AE only", "NotUsable", &[("<gameDependency version=\"1.6.0\"/>", "Recommended")], "ae.esp", "")])],
        )]),
        esp("ae_patch.esp"),
    ));
    let (_t, src) = fixture("", &xml, &["ae.esp", "ae_patch.esp"]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).expect("an unknown version does not block the install");
    assert!(w.warnings().iter().any(|m| m == GAME_VERSION_UNKNOWN), "{:?}", w.warnings());
    let s = w.current().expect("the AE step is shown");
    assert_eq!(s.name, "AE");
    assert_eq!((opt(&s, "AE only").kind, opt(&s, "AE only").selected), (OptionType::Recommended, true));
    finish(&mut w, &env);
    let report = w.plan_report(&env);
    assert_eq!(dests(&report.plan), ["ae.esp", "ae_patch.esp"]);
    assert!(report.warnings.iter().any(|m| m == GAME_VERSION_UNKNOWN), "{:?}", report.warnings);
    // A known version is still checked, without the warning.
    let old = Env::game("1.5.97.0");
    assert!(Wizard::open(&src, &old).unwrap_err().contains("1.6.0"));
    let ae = Env::game("1.6.1170.0");
    let w = Wizard::open(&src, &ae).unwrap();
    assert!(!w.warnings().iter().any(|m| m == GAME_VERSION_UNKNOWN));
    // No game condition at all: no warning either.
    let (_t2, plain) = fixture("", &config(&steps(&[step("S", "", &[group("g", "SelectAll", &[plug("p", "Optional", &esp("p.esp"))])])])), &["p.esp"]);
    assert!(Wizard::open(&plain, &env).unwrap().warnings().is_empty());
}

// ---- conditional installs, required files, priorities --------------------------------------

#[test]
fn conditional_file_installs_with_nested_operators() {
    let xml = config(
        "<requiredInstallFiles><file source=\"core.esp\"/></requiredInstallFiles>\
         <conditionalFileInstalls><patterns>\
         <pattern><dependencies operator=\"Or\"><fileDependency file=\"A.esp\" state=\"Active\"/>\
           <dependencies operator=\"And\"><fileDependency file=\"B.esp\" state=\"Inactive\"/><gameDependency version=\"1.6\"/></dependencies>\
         </dependencies><files><file source=\"patch_ab.esp\"/></files></pattern>\
         <pattern><dependencies><fileDependency file=\"C.esp\" state=\"Missing\"/></dependencies><files><file source=\"no_c.esp\"/></files></pattern>\
         </patterns></conditionalFileInstalls>",
    );
    let (_t, src) = fixture("", &xml, &["core.esp", "patch_ab.esp", "no_c.esp"]);
    let env = Env::game("1.6.1170.0").with("B.esp", FileState::Inactive).with("C.esp", FileState::Active);
    let w = Wizard::open(&src, &env).unwrap();
    assert!(w.is_done());
    assert_eq!(dests(&w.plan(&env)), ["core.esp", "patch_ab.esp"]);
    let env = Env::game("1.5.97").with("B.esp", FileState::Inactive);
    assert_eq!(dests(&w.plan(&env)), ["core.esp", "no_c.esp"]);
    let env = Env::default().with("a.esp", FileState::Active);
    assert_eq!(dests(&w.plan(&env)), ["core.esp", "no_c.esp", "patch_ab.esp"]);
}

#[test]
fn priorities_and_document_order() {
    let xml = config(&format!(
        "<requiredInstallFiles><file source=\"base/x.dds\" destination=\"textures/x.dds\"/><file source=\"base/y.dds\" destination=\"y.dds\"/></requiredInstallFiles>{}\
         <conditionalFileInstalls><patterns><pattern><dependencies><flagDependency flag=\"nope\" value=\"\"/></dependencies>\
         <files><file source=\"c/x.dds\" destination=\"textures/x.dds\" priority=\"5\"/></files></pattern></patterns></conditionalFileInstalls>",
        steps(&[step(
            "S",
            "",
            &[group(
                "g",
                "SelectAll",
                &[
                    plug("P1", "Optional", "<file source=\"p1/x.dds\" destination=\"Textures\\X.dds\" priority=\"5\"/>"),
                    plug("P2", "Optional", "<file source=\"p2/x.dds\" destination=\"textures/x.dds\" priority=\"1\"/><file source=\"p2/y.dds\" destination=\"Y.dds\"/>"),
                ],
            )],
        )])
    ));
    let (_t, src) = fixture("", &xml, &["base/x.dds", "base/y.dds", "c/x.dds", "p1/x.dds", "p2/x.dds", "p2/y.dds"]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    finish(&mut w, &env);
    let plan = w.plan(&env);
    // Sorted by (priority, document order), priorities carried into the plan.
    let order: Vec<(&str, i32)> = plan.files.iter().map(|f| (f.source.as_str(), f.priority)).collect();
    assert_eq!(order, [("base/x.dds", 0), ("base/y.dds", 0), ("p2/y.dds", 0), ("p2/x.dds", 1), ("p1/x.dds", 5), ("c/x.dds", 5)]);
    let winners: Vec<(&str, &str)> = plan.resolved().into_iter().map(|f| (f.dest.as_str(), f.source.as_str())).collect();
    assert_eq!(winners, [("Y.dds", "p2/y.dds"), ("textures/x.dds", "c/x.dds")]);
}

#[test]
fn always_install_and_install_if_usable() {
    let xml = config(&steps(&[step(
        "S",
        "",
        &[group(
            "g",
            "SelectAny",
            &[
                plug(
                    "P1",
                    "Optional",
                    "<file source=\"always.esp\" alwaysInstall=\"true\"/><file source=\"ifusable.esp\" installIfUsable=\"1\"/><file source=\"normal.esp\"/>",
                ),
                plug("P2", "NotUsable", "<file source=\"ifusable2.esp\" installIfUsable=\"true\"/><folder source=\"always2\" alwaysInstall=\"true\"/>"),
            ],
        )],
    )]));
    let (_t, src) = fixture("", &xml, &["always.esp", "ifusable.esp", "normal.esp", "ifusable2.esp", "always2/a.txt"]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    assert!(shown(&w)[0].1.is_empty());
    w.next(&none(), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["always.esp", "always2/a.txt", "ifusable.esp"]);
}

// ---- destinations, wrapper folders, case and slashes --------------------------------------

#[test]
fn file_and_folder_destinations() {
    let required = [
        "<file source=\"core\\plugin.esp\"/>",                         // no destination: the source path
        "<file source=\"Core/Plugin.esp\" destination=\"\"/>",         // empty: file name at the root
        "<file source=\"CORE/PLUGIN.ESP\" destination=\"Renamed.esp\"/>", // renamed
        "<file source=\"Core/Plugin.esp\" destination=\"Optional\\\"/>",  // folder-like: keeps the name
        "<folder source=\"core/textures\" destination=\"textures\"/>", // folder contents, archive case
        "<folder source=\"Opt/Meshes\"/>",                             // folder, no destination
        "<folder source=\"Opt\" destination=\"\"/>",                   // folder into the root
        "<file source=\"Opt/Meshes\" destination=\"x/\"/>",            // <file> naming a folder (MO2 copies it)
        "<file source=\"..\\..\\Opt\\readme.txt\" destination=\"..\\..\\Windows\\evil.txt\"/>",
        "<file source=\"Opt/readme.txt\" destination=\"C:\\x.txt\"/>",
        "<folder source=\"no folder\"/>",                              // MO2 idiom, silently nothing
    ]
    .concat();
    let xml = config(&format!("<requiredInstallFiles>{required}</requiredInstallFiles>"));
    let (_t, src) = fixture(
        "MyMod v1/",
        &xml,
        &["Core/Plugin.esp", "Core/Textures/A.dds", "Core/Textures/Sub/B.dds", "Opt/readme.txt", "Opt/Meshes/m.nif"],
    );
    let env = Env::default();
    let w = Wizard::open(&src, &env).unwrap();
    let report = w.plan_report(&env);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let pairs: Vec<(String, String)> = report.plan.files.iter().map(|f| (f.dest.clone(), f.source.clone())).collect();
    let expect = [
        ("core/plugin.esp", "MyMod v1/Core/Plugin.esp"),
        ("Plugin.esp", "MyMod v1/Core/Plugin.esp"),
        ("Renamed.esp", "MyMod v1/Core/Plugin.esp"),
        ("Optional/Plugin.esp", "MyMod v1/Core/Plugin.esp"),
        ("textures/A.dds", "MyMod v1/Core/Textures/A.dds"),
        ("textures/Sub/B.dds", "MyMod v1/Core/Textures/Sub/B.dds"),
        ("Opt/Meshes/m.nif", "MyMod v1/Opt/Meshes/m.nif"),
        ("Meshes/m.nif", "MyMod v1/Opt/Meshes/m.nif"),
        ("readme.txt", "MyMod v1/Opt/readme.txt"),
        ("x/Meshes/m.nif", "MyMod v1/Opt/Meshes/m.nif"),
        ("Windows/evil.txt", "MyMod v1/Opt/readme.txt"),
        ("C_/x.txt", "MyMod v1/Opt/readme.txt"),
    ];
    let expect: Vec<(String, String)> = expect.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(pairs, expect);
    // Every planned source is a real file of the source listing.
    for f in &report.plan.files {
        assert!(src.files().iter().any(|e| e.path == f.source), "{}", f.source);
    }
}

#[test]
fn fomod_folder_lookup() {
    let xml = config("<requiredInstallFiles><file source=\"a.esp\"/></requiredInstallFiles>");
    // Two nested single wrappers, upper-case FOMOD, lower-case moduleconfig.xml.
    let t = TempDir::new("wrap");
    write(&t.0, "Outer/Inner/FOMOD/moduleconfig.XML", xml.as_bytes());
    write(&t.0, "Outer/Inner/a.esp", b"x");
    let src = DirSource::open(&t.0).unwrap();
    let w = Wizard::open(&src, &Env::default()).unwrap();
    let plan = w.plan(&Env::default());
    assert_eq!(plan.files[0].source, "Outer/Inner/a.esp");
    assert_eq!(plan.files[0].dest, "a.esp");

    // A wrapper next to another top-level entry is not searched (MO2).
    let t2 = TempDir::new("nofomod");
    write(&t2.0, "Wrapper/fomod/ModuleConfig.xml", xml.as_bytes());
    write(&t2.0, "readme.txt", b"x");
    let err = Wizard::open(&DirSource::open(&t2.0).unwrap(), &Env::default()).unwrap_err();
    assert!(err.contains("нет папки fomod"), "{err}");

    // fomod folder without ModuleConfig.xml.
    let t3 = TempDir::new("noconfig");
    write(&t3.0, "fomod/info.xml", b"<fomod><Name>x</Name></fomod>");
    let err = Wizard::open(&DirSource::open(&t3.0).unwrap(), &Env::default()).unwrap_err();
    assert!(err.contains("ModuleConfig.xml"), "{err}");
}

// ---- order ---------------------------------------------------------------------------------

#[test]
fn order_of_steps_groups_and_options() {
    let p = |n: &str| plug(n, "Optional", "");
    let xml = config(&format!(
        "<installSteps>\
           <installStep name=\"b step\"><optionalFileGroups order=\"Descending\">\
             <group name=\"alpha\" type=\"SelectAny\"><plugins>{}{}{}</plugins></group>\
             <group name=\"Beta\" type=\"SelectAny\"><plugins order=\"Descending\">{}{}</plugins></group>\
           </optionalFileGroups></installStep>\
           <installStep name=\"A step\"><optionalFileGroups>\
             <group name=\"z\" type=\"SelectAny\"><plugins order=\"Explicit\">{}{}</plugins></group>\
             <group name=\"Y\" type=\"SelectAny\"><plugins>{}{}</plugins></group>\
           </optionalFileGroups></installStep>\
         </installSteps>",
        p("pear"),
        p("Apple"),
        p("banana"),
        p("one"),
        p("two"),
        p("second"),
        p("first"),
        p("b"),
        p("a"),
    ));
    let (_t, src) = fixture("", &xml, &[]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    let layout = |s: &StepView| -> Vec<(String, Vec<String>)> {
        s.groups.iter().map(|g| (g.name.clone(), g.options.iter().map(|o| o.name.clone()).collect())).collect()
    };
    let s = w.current().unwrap();
    assert_eq!(s.name, "A step");
    assert_eq!(layout(&s), [("Y".to_string(), vec!["a".to_string(), "b".to_string()]), ("z".into(), vec!["second".into(), "first".into()])]);
    assert_eq!(s.groups[1].options[0].id, "s0g1o0");
    w.next(&none(), &env).unwrap();
    let s = w.current().unwrap();
    assert_eq!(s.name, "b step");
    assert_eq!(
        layout(&s),
        [("Beta".to_string(), vec!["two".to_string(), "one".to_string()]), ("alpha".into(), vec!["Apple".into(), "banana".into(), "pear".into()])]
    );
}

// ---- encodings, broken input ---------------------------------------------------------------

fn russian_config(decl: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"{decl}\"?>\n<config><moduleName>Мод</moduleName>{}</config>",
        steps(&[step("Шаг первый", "", &[group("Броня", "SelectAny", &[plug("Лёгкая", "Optional", &esp("a.esp"))])])])
    )
}

#[test]
fn utf16_and_cp1251_configs() {
    let env = Env::default();
    // UTF-16 LE with BOM (what FOMOD Creation Tool writes).
    let xml = russian_config("UTF-16");
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(|u| u.to_le_bytes()));
    let t = TempDir::new("u16");
    write(&t.0, "fomod/ModuleConfig.xml", &bytes);
    write(&t.0, "a.esp", b"x");
    let w = Wizard::open(&DirSource::open(&t.0).unwrap(), &env).unwrap();
    let s = w.current().unwrap();
    assert_eq!((s.name.as_str(), s.module.name.as_str()), ("Шаг первый", "Мод"));
    assert_eq!(s.groups[0].options[0].name, "Лёгкая");

    // UTF-16 BE with BOM.
    let mut be = vec![0xFE, 0xFF];
    be.extend(xml.encode_utf16().flat_map(|u| u.to_be_bytes()));
    write(&t.0, "fomod/ModuleConfig.xml", &be);
    assert_eq!(Wizard::open(&DirSource::open(&t.0).unwrap(), &env).unwrap().current().unwrap().name, "Шаг первый");

    // windows-1251, declared.
    let xml = russian_config("windows-1251");
    let (cp, _, _) = encoding_rs::WINDOWS_1251.encode(&xml);
    write(&t.0, "fomod/ModuleConfig.xml", &cp);
    let w = Wizard::open(&DirSource::open(&t.0).unwrap(), &env).unwrap();
    assert_eq!(w.current().unwrap().groups[0].name, "Броня");

    // windows-1251 declared as UTF-8 (broken file): guessed.
    let xml = russian_config("utf-8");
    let (cp, _, _) = encoding_rs::WINDOWS_1251.encode(&xml);
    write(&t.0, "fomod/ModuleConfig.xml", &cp);
    let w = Wizard::open(&DirSource::open(&t.0).unwrap(), &env).unwrap();
    assert_eq!(w.current().unwrap().groups[0].options[0].name, "Лёгкая");
}

#[test]
fn missing_sources_are_warnings() {
    let xml = config(&steps(&[step(
        "S",
        "",
        &[group("g", "SelectAll", &[plug("P", "Optional", "<file source=\"there.esp\"/><file source=\"gone.esp\"/><folder source=\"nofolder\"/>")])],
    )]));
    let (_t, src) = fixture("", &xml, &["there.esp"]);
    let env = Env::default();
    let mut w = Wizard::open(&src, &env).unwrap();
    w.next(&none(), &env).unwrap();
    let r = w.plan_report(&env);
    assert_eq!(dests(&r.plan), ["there.esp"]);
    assert_eq!(r.warnings.len(), 2);
    assert!(r.warnings[0].contains("gone.esp") && r.warnings[1].contains("nofolder"), "{:?}", r.warnings);
}

#[test]
fn broken_xml_and_tolerated_slips() {
    let env = Env::default();
    let (_t, src) = fixture("", "<config><installSteps><installStep name=\"x\"", &[]);
    let err = Wizard::open(&src, &env).unwrap_err();
    assert!(err.contains("Не удалось разобрать"), "{err}");

    let (_t, src) = fixture("", "<notconfig/>", &[]);
    assert!(Wizard::open(&src, &env).unwrap_err().contains("<config>"));

    // Bare &, HTML entities, unknown elements, odd case, unknown group type: still works.
    let xml = "<?xml version=\"1.0\"?><config><moduleName>Tom & Jerry&nbsp;&amp; co</moduleName><unknownThing/>\
               <installSteps><installStep name=\"S\"><optionalFileGroups><group name=\"G\" type=\"selectany\">\
               <plugins><plugin name=\"P\"><description>Meshes & Textures &copy;</description><files><FILE source=\"a.esp\"/></files>\
               <typeDescriptor><type name=\"recommended\"/></typeDescriptor></plugin></plugins></group>\
               <group name=\"H\" type=\"Weird\"><plugins><plugin name=\"Q\"><typeDescriptor><type name=\"Strange\"/></typeDescriptor></plugin>\
               <plugin name=\"R\"/></plugins></group></optionalFileGroups></installStep></installSteps></config>";
    let (_t, src) = fixture("", xml, &["a.esp"]);
    let mut w = Wizard::open(&src, &env).unwrap();
    assert_eq!(w.module().name, "Tom & Jerry\u{a0}& co");
    let s = w.current().unwrap();
    assert_eq!(s.groups[0].options[0].description, "Meshes & Textures ©");
    assert_eq!(s.groups[0].options[0].kind, OptionType::Recommended);
    assert_eq!(s.groups[1].kind, GroupType::SelectAny);
    assert_eq!(w.warnings().len(), 3, "{:?}", w.warnings());
    w.next(&none(), &env).unwrap();
    assert_eq!(dests(&w.plan(&env)), ["a.esp"]);
}

#[test]
fn module_dependencies_block_with_a_clear_reason() {
    let xml = config(
        "<moduleDependencies operator=\"And\"><fileDependency file=\"SKSE/Plugins/required.dll\" state=\"Active\"/>\
         <gameDependency version=\"1.6.0\"/></moduleDependencies>\
         <requiredInstallFiles><file source=\"a.esp\"/></requiredInstallFiles>",
    );
    let (_t, src) = fixture("", &xml, &["a.esp"]);
    let err = Wizard::open(&src, &Env::game("1.6.1170.0")).unwrap_err();
    assert!(err.contains("«Test Mod» нельзя установить") && err.contains("required.dll") && err.contains("отсутствует"), "{err}");
    let env = Env::game("1.5.97.0").with("skse\\plugins\\REQUIRED.dll", FileState::Active);
    let err = Wizard::open(&src, &env).unwrap_err();
    assert!(err.contains("1.6.0") && err.contains("1.5.97.0"), "{err}");
    let env = Env::game("1.6.1170.0").with("skse/plugins/required.dll", FileState::Active);
    assert!(Wizard::open(&src, &env).unwrap().is_done());
}

// ---- info.xml, images ----------------------------------------------------------------------

fn png(w: u32, h: u32, alpha: bool) -> Vec<u8> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let enc = image::codecs::png::PngEncoder::new(&mut out);
    if alpha {
        let img = image::RgbaImage::from_fn(w, h, |x, _| image::Rgba([200, 10, 10, (x % 200) as u8]));
        enc.write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).unwrap();
    } else {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 128]));
        enc.write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8).unwrap();
    }
    out
}

#[test]
fn info_and_images() {
    let xml = config(&format!(
        "<moduleImage path=\"fomod\\Header.PNG\"/>{}",
        steps(&[step(
            "S",
            "",
            &[group(
                "g",
                "SelectAny",
                &[
                    "<plugin name=\"Pic\"><description>d</description><image path=\"fomod\\images\\opt.png\"/><typeDescriptor><type name=\"Optional\"/></typeDescriptor></plugin>".to_string(),
                    "<plugin name=\"Alpha\"><description>d</description><image path=\"images/alpha.png\"/><typeDescriptor><type name=\"Optional\"/></typeDescriptor></plugin>".to_string(),
                    "<plugin name=\"Broken\"><description>d</description><image path=\"fomod/broken.png\"/><typeDescriptor><type name=\"Optional\"/></typeDescriptor></plugin>".to_string(),
                    "<plugin name=\"Missing\"><description>d</description><image path=\"fomod/nothere.png\"/><typeDescriptor><type name=\"Optional\"/></typeDescriptor></plugin>".to_string(),
                ],
            )],
        )])
    ));
    let t = TempDir::new("img");
    write(&t.0, "Wrap/fomod/ModuleConfig.xml", xml.as_bytes());
    write(
        &t.0,
        "Wrap/fomod/info.xml",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><fomod><Name>Info Name</Name><Author>Someone</Author>\
         <Version MachineVersion=\"1.2\">1.2.0</Version><Website>https://example.org/mod</Website>\
         <Description>Desc</Description><Id>123</Id></fomod>"
            .as_bytes(),
    );
    write(&t.0, "Wrap/fomod/header.png", &png(1600, 400, false));
    write(&t.0, "Wrap/fomod/Images/Opt.png", &png(320, 200, false));
    write(&t.0, "Wrap/fomod/images/alpha.png", &png(100, 50, true));
    write(&t.0, "Wrap/fomod/broken.png", b"\x89PNG\r\n\x1a\nnot really");
    let src = DirSource::open(&t.0).unwrap();
    let w = Wizard::open(&src, &Env::default()).unwrap();
    let m = w.module();
    assert_eq!(m.name, "Test Mod");
    assert_eq!(m.author.as_deref(), Some("Someone"));
    assert_eq!(m.version.as_deref(), Some("1.2.0"));
    assert_eq!(m.website.as_deref(), Some("https://example.org/mod"));
    assert!(m.image.as_deref().unwrap().starts_with("data:image/jpeg;base64,"));
    assert_eq!(w.info().name.as_deref(), Some("Info Name"));
    assert_eq!(w.info().id.as_deref(), Some("123"));
    let s = w.current().unwrap();
    assert!(opt(&s, "Pic").image.as_deref().unwrap().starts_with("data:image/jpeg;base64,"));
    // Relative to fomod/ (an authoring slip) still found; transparency keeps PNG.
    assert!(opt(&s, "Alpha").image.as_deref().unwrap().starts_with("data:image/png;base64,"));
    assert!(opt(&s, "Broken").image.is_none());
    assert!(opt(&s, "Missing").image.is_none());
    // Downscaled to 640 px wide.
    let url = m.image.unwrap();
    let b64 = url.split(',').nth(1).unwrap();
    let img = image::load_from_memory(&unbase64(b64)).unwrap();
    assert_eq!((img.width(), img.height()), (640, 160));
}

#[test]
fn default_screenshot_and_info_name_fallback() {
    let t = TempDir::new("shot");
    write(&t.0, "fomod/ModuleConfig.xml", b"<config><requiredInstallFiles><file source=\"a.esp\"/></requiredInstallFiles></config>");
    write(&t.0, "fomod/info.xml", b"<fomod><Name>From Info</Name></fomod>");
    write(&t.0, "fomod/screenshot.png", &png(50, 50, false));
    write(&t.0, "a.esp", b"x");
    let mut w = Wizard::open(&DirSource::open(&t.0).unwrap(), &Env::default()).unwrap();
    assert_eq!(w.module().name, "From Info");
    assert!(w.module().image.is_some());
    assert!(w.is_done());
    assert!(w.back().is_err());
}

fn unbase64(s: &str) -> Vec<u8> {
    let val = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            _ => 63,
        }
    };
    let mut out = Vec::new();
    for chunk in s.as_bytes().chunks(4) {
        let pad = chunk.iter().filter(|&&c| c == b'=').count();
        let n = chunk.iter().fold(0u32, |acc, &c| (acc << 6) | if c == b'=' { 0 } else { val(c) });
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    out
}

// ---- contract shape ------------------------------------------------------------------------

#[test]
fn views_serialise_like_the_contract() {
    let xml = config(&steps(&[step("S", "", &[group("G", "SelectExactlyOne", &[plug("A", "Optional", ""), plug("B", "NotUsable", "")])])]));
    let (_t, src) = fixture("", &xml, &[]);
    let mut w = Wizard::open(&src, &Env::default()).unwrap();
    let json = json::to_string(&w.current().unwrap());
    assert_eq!(
        json,
        "{\"module\":{\"name\":\"Test Mod\",\"author\":null,\"version\":null,\"website\":null,\"image\":null},\
         \"index\":0,\"name\":\"S\",\"groups\":[{\"id\":\"s0g0\",\"name\":\"G\",\"type\":\"selectExactlyOne\",\"options\":[\
         {\"id\":\"s0g0o0\",\"name\":\"A\",\"description\":\"A desc\",\"image\":null,\"type\":\"optional\",\"selected\":true,\"disabled\":false,\"pick\":null},\
         {\"id\":\"s0g0o1\",\"name\":\"B\",\"description\":\"B desc\",\"image\":null,\"type\":\"notUsable\",\"selected\":false,\"disabled\":true,\"pick\":null}]}],\
         \"canBack\":false,\"isLast\":true,\"recommended\":[]}"
    );
    w.next(&none(), &Env::default()).unwrap();
    assert_eq!(json::to_string(&w.summary()), "{\"choices\":[{\"step\":\"S\",\"group\":\"G\",\"options\":[\"A\"]}]}");
    for (t, s) in [
        (GroupType::SelectAtMostOne, "\"selectAtMostOne\""),
        (GroupType::SelectAtLeastOne, "\"selectAtLeastOne\""),
        (GroupType::SelectAll, "\"selectAll\""),
        (GroupType::SelectAny, "\"selectAny\""),
    ] {
        assert_eq!(json::to_string(&t), s);
    }
    for (t, s) in [(OptionType::Required, "\"required\""), (OptionType::Recommended, "\"recommended\""), (OptionType::CouldBeUsable, "\"couldBeUsable\"")] {
        assert_eq!(json::to_string(&t), s);
    }
}

#[test]
fn wizard_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Wizard>();
}

/// Minimal JSON writer for the shape test (the crate has no serde_json).
mod json {
    use serde::ser::{self, Impossible, Serialize, SerializeSeq, SerializeStruct, Serializer};
    use std::fmt;

    #[derive(Debug)]
    pub struct Error(String);
    impl fmt::Display for Error {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl std::error::Error for Error {}
    impl ser::Error for Error {
        fn custom<T: fmt::Display>(msg: T) -> Self {
            Error(msg.to_string())
        }
    }

    pub fn to_string<T: Serialize>(v: &T) -> String {
        let mut j = J(String::new());
        v.serialize(&mut j).unwrap();
        j.0
    }

    pub struct J(String);
    pub struct Compound<'a> {
        j: &'a mut J,
        first: bool,
    }
    type R = Result<(), Error>;
    type No = Impossible<(), Error>;

    impl J {
        fn str(&mut self, s: &str) {
            self.0.push('"');
            for c in s.chars() {
                match c {
                    '"' => self.0.push_str("\\\""),
                    '\\' => self.0.push_str("\\\\"),
                    '\n' => self.0.push_str("\\n"),
                    c => self.0.push(c),
                }
            }
            self.0.push('"');
        }
    }

    impl<'a> Serializer for &'a mut J {
        type Ok = ();
        type Error = Error;
        type SerializeSeq = Compound<'a>;
        type SerializeTuple = No;
        type SerializeTupleStruct = No;
        type SerializeTupleVariant = No;
        type SerializeMap = No;
        type SerializeStruct = Compound<'a>;
        type SerializeStructVariant = No;
        fn serialize_bool(self, v: bool) -> R {
            self.0.push_str(if v { "true" } else { "false" });
            Ok(())
        }
        fn serialize_i8(self, v: i8) -> R {
            self.serialize_i64(i64::from(v))
        }
        fn serialize_i16(self, v: i16) -> R {
            self.serialize_i64(i64::from(v))
        }
        fn serialize_i32(self, v: i32) -> R {
            self.serialize_i64(i64::from(v))
        }
        fn serialize_i64(self, v: i64) -> R {
            self.0.push_str(&v.to_string());
            Ok(())
        }
        fn serialize_u8(self, v: u8) -> R {
            self.serialize_u64(u64::from(v))
        }
        fn serialize_u16(self, v: u16) -> R {
            self.serialize_u64(u64::from(v))
        }
        fn serialize_u32(self, v: u32) -> R {
            self.serialize_u64(u64::from(v))
        }
        fn serialize_u64(self, v: u64) -> R {
            self.0.push_str(&v.to_string());
            Ok(())
        }
        fn serialize_f32(self, v: f32) -> R {
            self.serialize_f64(f64::from(v))
        }
        fn serialize_f64(self, v: f64) -> R {
            self.0.push_str(&v.to_string());
            Ok(())
        }
        fn serialize_char(self, v: char) -> R {
            self.str(&v.to_string());
            Ok(())
        }
        fn serialize_str(self, v: &str) -> R {
            self.str(v);
            Ok(())
        }
        fn serialize_bytes(self, _: &[u8]) -> R {
            Err(ser::Error::custom("bytes"))
        }
        fn serialize_none(self) -> R {
            self.0.push_str("null");
            Ok(())
        }
        fn serialize_some<T: ?Sized + Serialize>(self, v: &T) -> R {
            v.serialize(self)
        }
        fn serialize_unit(self) -> R {
            self.serialize_none()
        }
        fn serialize_unit_struct(self, _: &'static str) -> R {
            self.serialize_none()
        }
        fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> R {
            self.str(variant);
            Ok(())
        }
        fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _: &'static str, v: &T) -> R {
            v.serialize(self)
        }
        fn serialize_newtype_variant<T: ?Sized + Serialize>(self, _: &'static str, _: u32, _: &'static str, _: &T) -> R {
            Err(ser::Error::custom("newtype variant"))
        }
        fn serialize_seq(self, _: Option<usize>) -> Result<Compound<'a>, Error> {
            self.0.push('[');
            Ok(Compound { j: self, first: true })
        }
        fn serialize_tuple(self, _: usize) -> Result<No, Error> {
            Err(ser::Error::custom("tuple"))
        }
        fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<No, Error> {
            Err(ser::Error::custom("tuple struct"))
        }
        fn serialize_tuple_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> Result<No, Error> {
            Err(ser::Error::custom("tuple variant"))
        }
        fn serialize_map(self, _: Option<usize>) -> Result<No, Error> {
            Err(ser::Error::custom("map"))
        }
        fn serialize_struct(self, _: &'static str, _: usize) -> Result<Compound<'a>, Error> {
            self.0.push('{');
            Ok(Compound { j: self, first: true })
        }
        fn serialize_struct_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> Result<No, Error> {
            Err(ser::Error::custom("struct variant"))
        }
    }

    impl SerializeSeq for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_element<T: ?Sized + Serialize>(&mut self, v: &T) -> R {
            if !self.first {
                self.j.0.push(',');
            }
            self.first = false;
            v.serialize(&mut *self.j)
        }
        fn end(self) -> R {
            self.j.0.push(']');
            Ok(())
        }
    }

    impl SerializeStruct for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, v: &T) -> R {
            if !self.first {
                self.j.0.push(',');
            }
            self.first = false;
            self.j.str(key);
            self.j.0.push(':');
            v.serialize(&mut *self.j)
        }
        fn end(self) -> R {
            self.j.0.push('}');
            Ok(())
        }
    }
}

// ---- real archives (read-only check, run explicitly) --------------------------------------

/// A 7-Zip listing (`7z l -slt`) of the whole archive + the extracted `fomod/` and images.
struct ListingSource {
    files: Vec<SourceEntry>,
    extracted: Option<DirSource>,
}

impl ModSource for ListingSource {
    fn files(&self) -> &[SourceEntry] {
        &self.files
    }
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        match &self.extracted {
            Some(d) => d.read(path),
            None => Err(format!("не извлечён: {path}")),
        }
    }
}

fn parse_listing(text: &str) -> Vec<SourceEntry> {
    let text = text.trim_start_matches('\u{feff}');
    let mut out = Vec::new();
    let mut started = false;
    let (mut path, mut size, mut dir): (Option<String>, u64, bool) = (None, 0, false);
    let flush = |out: &mut Vec<SourceEntry>, path: &mut Option<String>, size: &mut u64, dir: &mut bool| {
        if let Some(p) = path.take()
            && !*dir
        {
            out.push(SourceEntry { path: p, size: *size });
        }
        *size = 0;
        *dir = false;
    };
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with("----------") {
            started = true;
            continue;
        }
        if !started {
            continue;
        }
        if let Some(p) = line.strip_prefix("Path = ") {
            flush(&mut out, &mut path, &mut size, &mut dir);
            path = Some(p.replace('\\', "/"));
        } else if let Some(s) = line.strip_prefix("Size = ") {
            size = s.trim().parse().unwrap_or(0);
        } else if line.starts_with("Folder = +") || line.starts_with("Attributes = D") {
            dir = true;
        }
    }
    flush(&mut out, &mut path, &mut size, &mut dir);
    out
}

/// Files under `root`, as lookup keys.
fn list_dir(root: &Path) -> Vec<String> {
    let src = DirSource::open(root).unwrap();
    src.files().iter().map(|f| key(&f.path)).collect()
}

struct AllEnv(FileState);

impl FomodEnv for AllEnv {
    fn file_state(&self, _: &str) -> FileState {
        self.0
    }
    fn game_version(&self) -> Option<String> {
        Some("1.6.1170.0".into())
    }
    fn script_extender_version(&self) -> Option<String> {
        Some("2.2.6".into())
    }
}

#[test]
#[ignore = "needs DXMOD_FOMOD_REAL: folders made by 7z from the owner's downloads"]
fn real_archives() {
    let Some(root) = std::env::var_os("DXMOD_FOMOD_REAL") else {
        return;
    };
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.path()).collect();
    dirs.sort();
    // Optional: the MO2 mods folder, to compare default-choice plans with what MO2 installed
    // (read-only; installationFile in meta.ini -> archive file name).
    let mut installed: HashMap<String, PathBuf> = HashMap::new();
    if let Some(mods) = std::env::var_os("DXMOD_FOMOD_MODS") {
        for m in std::fs::read_dir(mods).unwrap().flatten() {
            let Ok(meta) = std::fs::read(m.path().join("meta.ini")) else { continue };
            let meta = String::from_utf8_lossy(&meta);
            if let Some(line) = meta.lines().find(|l| l.starts_with("installationFile=")) {
                let file = line["installationFile=".len()..].trim();
                let name = file.rsplit(['/', '\\']).next().unwrap_or(file).to_lowercase();
                if !name.is_empty() {
                    installed.insert(name, m.path());
                }
            }
        }
    }
    let (mut found, mut opened, mut planned) = (0, 0, 0);
    let mut failures = Vec::new();
    for dir in dirs {
        let Ok(listing) = std::fs::read(dir.join("listing.txt")) else { continue };
        let archive = std::fs::read_to_string(dir.join("archive.txt")).unwrap_or_default().trim().to_owned();
        let files = parse_listing(&String::from_utf8_lossy(&listing));
        if find_fomod_dir(&files).is_none_or(|d| !files.iter().any(|f| key(&f.path) == key(&format!("{d}/ModuleConfig.xml")))) {
            continue;
        }
        found += 1;
        let extracted = DirSource::open(&dir.join("x")).ok();
        let src = ListingSource { files, extracted };
        for (label, env) in [("missing", AllEnv(FileState::Missing)), ("active", AllEnv(FileState::Active))] {
            let t0 = std::time::Instant::now();
            let mut w = match Wizard::open(&src, &env) {
                Ok(w) => w,
                Err(e) => {
                    failures.push(format!("{archive} [{label}]: open: {e}"));
                    continue;
                }
            };
            if label == "missing" {
                opened += 1;
            }
            let open_ms = t0.elapsed().as_millis();
            let mut steps = 0;
            let mut err = None;
            while !w.is_done() && steps < 200 {
                if let Err(e) = w.next(&none(), &env) {
                    err = Some(e);
                    break;
                }
                steps += 1;
            }
            if let Some(e) = err {
                failures.push(format!("{archive} [{label}]: next: {e}"));
                continue;
            }
            let report = w.plan_report(&env);
            for f in &report.plan.files {
                assert!(src.files.iter().any(|e| e.path == f.source), "{archive}: planned source not in listing: {}", f.source);
            }
            let images = w.cfg.steps.iter().flat_map(|s| &s.groups).flat_map(|g| &g.plugins).filter(|p| p.image.is_some()).count();
            let shown = w.images.len();
            if label == "missing" {
                planned += 1;
            }
            println!(
                "{archive} [{label}]: steps {steps}, files {} (resolved {}), plugins {:?}, warnings {}, images {shown}/{images}, open {open_ms} ms",
                report.plan.files.len(),
                report.plan.resolved().len(),
                report.plan.plugins(),
                report.warnings.len(),
            );
            for wn in report.warnings.iter().chain(w.warnings()) {
                println!("    ! {wn}");
            }
            if label == "missing" {
                if let Some(installed) = installed.get(&archive.to_lowercase()) {
                    let planned: std::collections::BTreeSet<String> =
                        report.plan.resolved().into_iter().map(|f| key(&f.dest)).collect();
                    let have: std::collections::BTreeSet<String> = list_dir(installed)
                        .into_iter()
                        .filter(|p| p != "meta.ini" && !p.starts_with("fomod/"))
                        .collect();
                    let missing: Vec<&String> = planned.iter().filter(|p| !have.contains(*p)).collect();
                    println!(
                        "    vs MO2 install «{}»: planned {}, present {}, only installed {}{}",
                        installed.file_name().unwrap().to_string_lossy(),
                        planned.len(),
                        planned.len() - missing.len(),
                        have.iter().filter(|p| !planned.contains(*p)).count(),
                        if missing.is_empty() { String::new() } else { format!(", e.g. not installed: {:?}", &missing[..missing.len().min(3)]) }
                    );
                }
                let paths: std::collections::BTreeSet<&str> = w
                    .cfg
                    .steps
                    .iter()
                    .flat_map(|s| &s.groups)
                    .flat_map(|g| &g.plugins)
                    .filter_map(|p| p.image.as_deref())
                    .collect();
                for path in paths {
                    match w.resolve_image(path) {
                        None => println!("    image not in archive: {path}"),
                        Some(i) if w.image_for(path).is_none() => {
                            println!("    image not converted: {path} ({} bytes)", w.files[i].size)
                        }
                        Some(_) => {}
                    }
                }
            }
        }
    }
    println!("FOMOD archives found {found}, opened {opened}, planned {planned}");
    for f in &failures {
        println!("FAIL {f}");
    }
}

// ---- «Помощник установки» accessors -----------------------------------------------------------

/// The files of one option (any step, chosen or not) and the plan of the choices so far.
#[test]
fn option_files_and_plan_so_far() {
    let xml = config(&format!(
        "<requiredInstallFiles><file source=\"core.esp\"/></requiredInstallFiles>{}",
        steps(&[
            step("Body", "", &[group("Body", "SelectExactlyOne", &[
                plug("UBE", "Optional", &format!("{}<folder source=\"ube\" destination=\"\"/>", esp("ube patch.esp"))),
                plug("CBBE", "Optional", &esp("cbbe patch.esp")),
            ])]),
            step("Extras", "", &[group("Extras", "SelectAny", &[plug("DLL", "Optional", "<file source=\"x.dll\" destination=\"SKSE/Plugins/x.dll\"/>")])]),
        ])
    ));
    let (_t, src) = fixture("", &xml, &["core.esp", "ube patch.esp", "cbbe patch.esp", "ube/meshes/a.nif", "x.dll"]);
    let env = Env::game("1.6.1170.0");
    let mut w = Wizard::open(&src, &env).unwrap();
    assert_eq!(dests(&w.option_files("s0g0o0").unwrap()), ["meshes/a.nif", "ube patch.esp"]);
    assert_eq!(dests(&w.option_files("s1g0o0").unwrap()), ["SKSE/Plugins/x.dll"]);
    assert!(w.option_files("s0g0o9").is_none() && w.option_files("x").is_none() && w.option_files("s9g0o0").is_none());
    assert_eq!(w.all_options().len(), 3);
    assert_eq!(w.chosen_options(), [("s0g0o0".to_string(), "UBE".to_string())]);
    // Before the last step: required files and the shown default (UBE, the first option).
    assert_eq!(dests(&w.plan_so_far(&env).plan), ["core.esp", "meshes/a.nif", "ube patch.esp"]);
    assert!(w.plan(&env).files.is_empty(), "the final plan waits for the end");
    w.next(&sel(&[("s0g0", &["s0g0o1"])]), &env).unwrap();
    assert_eq!(dests(&w.plan_so_far(&env).plan), ["cbbe patch.esp", "core.esp"]);
    assert!(w.current().unwrap().groups[0].options[0].hints.is_empty());
    finish(&mut w, &env);
    assert_eq!(dests(&w.plan_so_far(&env).plan), dests(&w.plan(&env)));
}
