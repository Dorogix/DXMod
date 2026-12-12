//! «Умные патчи» stage C — FOMOD auto-tick (smart-patches-design.md §3, §5.3).
//!
//! `FomodOption.pick` is judged per option in [`super::hints::judge_option`] (the same cheap reads
//! as the badges); this module holds the wording and the step-level `FomodStep.recommended`:
//!
//! - **selectExactlyOne / selectAtMostOne:** only when exactly one usable option of the group has
//!   a pick and no option of the group has a critical hint (and no option is required, which
//!   forces the group): that option alone, replacing the default;
//! - **selectAny / selectAtLeastOne:** the current selection (required + recommended + previous
//!   choices) plus every pick;
//! - **selectAll:** never.
//!
//! A group is listed only when the proposed selection differs from the current one.

use doryx_install::fomod::{GroupType, GroupView, OptionType, OptionView, RecommendedGroup, StepView};

/// The option or plugin name says it is a patch («patch» / «патч», any case).
pub(crate) fn patch_word(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("patch") || l.contains("патч")
}

/// The Russian reason of a pick: «патч для ваших модов: A и B» (at most 3 names, then «и ещё N»);
/// one mod: «патч для вашего мода: A».
pub(crate) fn pick_reason(mods: &[String]) -> String {
    const MAX: usize = 3;
    let shown: Vec<&str> = mods.iter().take(MAX).map(String::as_str).collect();
    let more = mods.len().saturating_sub(MAX);
    match shown.as_slice() {
        [] => "патч для ваших модов".into(),
        [one] => format!("патч для вашего мода: {one}"),
        [rest @ .., last] if more == 0 => format!("патч для ваших модов: {} и {last}", rest.join(", ")),
        all => format!("патч для ваших модов: {} и ещё {more}", all.join(", ")),
    }
}

/// The option carries a critical badge (a missing / disabled master, a DLL that will not load).
pub(crate) fn critical(o: &OptionView) -> bool {
    o.hints.iter().any(|h| h.severity == "critical")
}

/// A pick the user may take: never on a required / not usable / forced option or a critical one.
fn pickable(o: &OptionView) -> bool {
    o.pick.is_some() && !o.disabled && !matches!(o.kind, OptionType::Required | OptionType::NotUsable) && !critical(o)
}

/// `FomodStep.recommended` of a step whose options carry their hints and picks.
pub(crate) fn step_recommended(step: &StepView) -> Vec<RecommendedGroup> {
    step.groups.iter().filter_map(group_recommended).collect()
}

fn group_recommended(g: &GroupView) -> Option<RecommendedGroup> {
    let ids: Vec<&str> = match g.kind {
        GroupType::SelectAll => return None,
        GroupType::SelectExactlyOne | GroupType::SelectAtMostOne => {
            if g.options.iter().any(|o| critical(o) || o.kind == OptionType::Required) {
                return None;
            }
            match g.options.iter().filter(|o| pickable(o)).collect::<Vec<_>>().as_slice() {
                [one] => vec![one.id.as_str()],
                _ => return None,
            }
        }
        GroupType::SelectAny | GroupType::SelectAtLeastOne => g
            .options
            .iter()
            .filter(|o| o.selected || o.kind == OptionType::Required || pickable(o))
            .map(|o| o.id.as_str())
            .collect(),
    };
    let current: Vec<&str> = g.options.iter().filter(|o| o.selected).map(|o| o.id.as_str()).collect();
    (ids != current).then(|| RecommendedGroup { group_id: g.id.clone(), option_ids: ids.into_iter().map(str::to_string).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doryx_install::fomod::{ModuleInfo, OptionHint};

    /// An option: `(name, type, selected, pick, critical)`.
    type Opt<'a> = (&'a str, OptionType, bool, bool, bool);

    fn group(id: &str, kind: GroupType, opts: &[Opt]) -> GroupView {
        GroupView {
            id: id.into(),
            name: id.into(),
            kind,
            options: opts
                .iter()
                .enumerate()
                .map(|(i, (name, ty, selected, pick, crit))| OptionView {
                    id: format!("{id}o{i}"),
                    name: name.to_string(),
                    description: String::new(),
                    image: None,
                    kind: *ty,
                    selected: *selected,
                    disabled: kind == GroupType::SelectAll || matches!(ty, OptionType::Required | OptionType::NotUsable),
                    hints: if *crit {
                        vec![OptionHint { severity: "critical".into(), text: "нет мастера: Gone.esm".into(), detail: String::new() }]
                    } else {
                        Vec::new()
                    },
                    pick: pick.then(|| "патч для ваших модов: Alpha Armor и Beta Blades".to_string()),
                })
                .collect(),
        }
    }

    fn step(groups: Vec<GroupView>) -> StepView {
        StepView {
            module: ModuleInfo { name: "Fixture".into(), author: None, version: None, website: None, image: None },
            index: 0,
            name: "Patches".into(),
            groups,
            can_back: false,
            is_last: true,
            recommended: Vec::new(),
        }
    }

    fn rec(g: GroupView) -> Option<Vec<String>> {
        let s = step(vec![g]);
        match step_recommended(&s).as_slice() {
            [] => None,
            [one] => {
                assert_eq!(one.group_id, s.groups[0].id);
                Some(one.option_ids.clone())
            }
            many => panic!("one group, {} items", many.len()),
        }
    }

    use OptionType::{CouldBeUsable, NotUsable, Optional, Recommended, Required};

    #[test]
    fn exactly_one_with_one_pick_replaces_the_default() {
        let g = group(
            "g",
            GroupType::SelectExactlyOne,
            &[("No patch", Recommended, true, false, false), ("Alpha + Beta", Optional, false, true, false), ("Gamma", Optional, false, false, false)],
        );
        assert_eq!(rec(g).unwrap(), ["go1"]);
        // Two picks: DXMod cannot choose between them.
        let g = group(
            "g",
            GroupType::SelectExactlyOne,
            &[("No patch", Recommended, true, false, false), ("Alpha + Beta", Optional, false, true, false), ("Alpha + Gamma", Optional, false, true, false)],
        );
        assert_eq!(rec(g), None);
        // The pick is already the default: nothing to change.
        let g = group("g", GroupType::SelectExactlyOne, &[("Alpha + Beta", Recommended, true, true, false), ("Other", Optional, false, false, false)]);
        assert_eq!(rec(g), None);
        // A pick on a not usable option is not the user's choice.
        let g = group("g", GroupType::SelectExactlyOne, &[("Default", Optional, true, false, false), ("VR patch", NotUsable, false, true, false)]);
        assert_eq!(rec(g), None);
    }

    #[test]
    fn a_critical_option_in_a_radio_group_blocks_the_pick() {
        let g = group(
            "g",
            GroupType::SelectExactlyOne,
            &[("Default", Recommended, true, false, false), ("Alpha + Beta", Optional, false, true, false), ("Broken", Optional, false, false, true)],
        );
        assert_eq!(rec(g), None);
        let g = group("g", GroupType::SelectAtMostOne, &[("Alpha + Beta", Optional, false, true, false), ("Broken", Optional, false, false, true)]);
        assert_eq!(rec(g), None);
        // A required option forces a radio group.
        let g = group("g", GroupType::SelectExactlyOne, &[("Core", Required, true, false, false), ("Alpha + Beta", Optional, false, true, false)]);
        assert_eq!(rec(g), None);
    }

    #[test]
    fn at_most_one_picks_from_nothing() {
        let g = group("g", GroupType::SelectAtMostOne, &[("Alpha + Beta", Optional, false, true, false), ("Other", CouldBeUsable, false, false, false)]);
        assert_eq!(rec(g).unwrap(), ["go0"]);
        let g = group("g", GroupType::SelectAtMostOne, &[("Default", Recommended, true, false, false), ("Alpha + Beta", Optional, false, true, false)]);
        assert_eq!(rec(g).unwrap(), ["go1"]);
        let g = group("g", GroupType::SelectAtMostOne, &[("A", Optional, false, true, false), ("B", Optional, false, true, false)]);
        assert_eq!(rec(g), None);
    }

    #[test]
    fn any_and_at_least_one_add_every_pick_to_the_defaults() {
        for kind in [GroupType::SelectAny, GroupType::SelectAtLeastOne] {
            let g = group(
                "g",
                kind,
                &[
                    ("Core", Required, true, false, false),
                    ("Textures", Recommended, true, false, false),
                    ("Alpha + Beta", Optional, false, true, false),
                    ("Extra", Optional, false, false, false),
                    ("Gamma patch", CouldBeUsable, false, true, false),
                    ("Broken", Optional, false, false, true),
                    ("VR", NotUsable, false, true, false),
                ],
            );
            assert_eq!(rec(g).unwrap(), ["go0", "go1", "go2", "go4"], "{kind:?}");
            // Two picks in a multi-choice group are both ticked; a critical option in it stays as
            // it is (ticked by the user here: kept, never touched).
            let g = group("g", kind, &[("A", Optional, false, true, false), ("B", Optional, false, true, false), ("Broken", Optional, true, false, true)]);
            assert_eq!(rec(g).unwrap(), ["go0", "go1", "go2"], "{kind:?}");
            // Every pick already selected (a step shown again): nothing.
            let g = group("g", kind, &[("A", Optional, true, true, false), ("B", Optional, false, false, false)]);
            assert_eq!(rec(g), None, "{kind:?}");
            // No pick at all: nothing.
            let g = group("g", kind, &[("A", Recommended, true, false, false), ("B", Optional, false, false, false)]);
            assert_eq!(rec(g), None, "{kind:?}");
        }
    }

    #[test]
    fn select_all_is_never_recommended() {
        let g = group("g", GroupType::SelectAll, &[("Core", Required, true, false, false), ("Alpha + Beta", Optional, false, true, false)]);
        assert_eq!(rec(g), None);
    }

    #[test]
    fn only_changed_groups_are_listed() {
        let s = step(vec![
            group("a", GroupType::SelectAny, &[("Extra", Optional, false, false, false)]),
            group("b", GroupType::SelectAny, &[("Alpha + Beta", Optional, false, true, false)]),
            group("c", GroupType::SelectAll, &[("Core", Required, true, false, false)]),
            group("d", GroupType::SelectExactlyOne, &[("No", Recommended, true, false, false), ("Alpha + Beta", Optional, false, true, false)]),
        ]);
        let r = step_recommended(&s);
        assert_eq!(r, [RecommendedGroup { group_id: "b".into(), option_ids: vec!["bo0".into()] }, RecommendedGroup { group_id: "d".into(), option_ids: vec!["do1".into()] }]);
    }

    #[test]
    fn json_shape() {
        let mut s = step(vec![group("s0g0", GroupType::SelectAny, &[("Plain", Optional, false, false, false), ("Alpha + Beta", Optional, false, true, false)])]);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["recommended"], serde_json::json!([]), "always sent, [] = nothing to tick");
        assert!(v["groups"][0]["options"][0]["pick"].is_null(), "always sent, null = no pick");
        assert_eq!(v["groups"][0]["options"][1]["pick"], "патч для ваших модов: Alpha Armor и Beta Blades");
        assert!(v["groups"][0]["options"][0].get("hints").is_none(), "no badges: left out as before");
        s.recommended = step_recommended(&s);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["recommended"], serde_json::json!([{ "groupId": "s0g0", "optionIds": ["s0g0o1"] }]));
    }

    #[test]
    fn reasons_and_patch_words() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(pick_reason(&names(&["Alpha Armor"])), "патч для вашего мода: Alpha Armor");
        assert_eq!(pick_reason(&names(&["Alpha Armor", "Beta Blades"])), "патч для ваших модов: Alpha Armor и Beta Blades");
        assert_eq!(pick_reason(&names(&["A", "B", "C"])), "патч для ваших модов: A, B и C");
        assert_eq!(pick_reason(&names(&["A", "B", "C", "D", "E"])), "патч для ваших модов: A, B, C и ещё 2");
        for yes in ["Alpha Patch", "ALPHA_PATCHES", "alphapatch.esp", "Патч для Alpha", "ПАТЧИ"] {
            assert!(patch_word(yes), "{yes}");
        }
        for no in ["Alpha Add-on", "Alpha UI Menu", "Плагин"] {
            assert!(!patch_word(no), "{no}");
        }
    }
}
