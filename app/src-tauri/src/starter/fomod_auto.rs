//! Automatic FOMOD choices of the starter pack.
//!
//! Every group starts from the installer's own defaults (required + recommended options; the
//! first option of a «pick exactly one» group, as MO2 does). In a single-choice group whose
//! options name a game version — `SSE v1.6.1170/1.6.1179(GOG) ("Anniversary Edition")`,
//! `SSE/AE v1.7.104+`, `SE-AE 1.6.1170`, `GOG 1.6.1179`, `Skyrim AE`, `VR v1.4.15.1` — the
//! option that matches the runtime wins (a number beats an edition word; `1.7.99+` covers
//! 1.7.104, `1.6.1170` does not cover 1.6.1179). Minor versions are not crossed: «and later»
//! from an older minor version (`1.6.640+` on 1.7.104) and the bare edition word «AE» on 1.7.x
//! — alone or combined, `Anniversary/Special Edition`, `SE/AE` — are not proof that a DLL fits
//! ([`UNPROVEN`]): the author could not know the newer game. When
//! no name matches but the installer itself recommends an option (its `gameDependency`
//! patterns), that recommendation is kept, unless the recommended option is such an unproven
//! one (a dependency written before the newer game says no more than its name).
//!
//! A group DXMod cannot decide safely stops the automatic install: a «pick exactly one» or
//! «at least one» group with several options and no recommendation, or a version group where
//! several options (or none) fit the game.
//!
//! «Умные патчи» stage C: on top of that result, the step's `recommended` (patches for mods the
//! build has, [`crate::helper::autotick`]) is applied to the groups it lists — in a multi-choice
//! group its patches are added; in a single-choice group the patch replaces the installer's
//! default, except in a version group, where the option for the game version stays (a DLL that
//! loads matters more than a patch). It never decides a group that needs the user's choice.

use std::cmp::Ordering;
use std::collections::HashMap;

use doryx_install::fomod::{GroupType, GroupView, OptionType, OptionView, StepView};

/// The game a FOMOD choice is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameRt {
    /// `[1, 6, 1170]`.
    pub v: [u64; 3],
    pub gog: bool,
}

/// Selections for `fomodNext` plus Russian notes on the version picks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepChoice {
    /// Group id -> option ids (every group of the step).
    pub selections: HashMap<String, Vec<String>>,
    /// `«DLL» → «SSE v1.6.1170…»`, one per decided version group; `«Патчи» → «X» (отмечено
    /// DXMod: патч для ваших модов: A и B)` per patch ticked from `recommended`.
    pub picks: Vec<String>,
}

/// How a version in an option name applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bound {
    /// `1.6.1170`.
    Exact,
    /// `1.6`, `1.6.x`.
    Prefix,
    /// `1.7.99+`, `1.6.629.0 and later`.
    AtLeast,
    /// `1.6.353 and earlier`, `up to 1.6.353`.
    AtMost,
    /// `pre-1.6.629`, `before 1.6.1130`.
    Below,
    /// `1.6.318–1.7.104`: the upper end.
    Range(Version),
}

type Version = [u64; 3];

/// The score of an option that names the game only by a lower bound of an older minor version
/// (`1.6.640+` on 1.7.104) or by the edition word «AE» on 1.7.x: not proof that it fits.
pub const UNPROVEN: i32 = -1;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tok {
    parts: Vec<u64>,
    bound: Bound,
}

/// The parts read at `b[i..]` (digits and dots, `.x` wildcard) and the end index.
fn read_version(b: &[u8], mut i: usize) -> (Vec<u64>, bool, usize) {
    let mut parts = Vec::new();
    let mut wildcard = false;
    loop {
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let digits = std::str::from_utf8(&b[start..i]).unwrap_or("");
        parts.push(digits.parse::<u64>().unwrap_or(u64::MAX));
        if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
            i += 1;
            continue;
        }
        if i + 1 < b.len() && b[i] == b'.' && matches!(b[i + 1], b'x' | b'*') {
            wildcard = true;
            i += 2;
        }
        break;
    }
    (parts, wildcard, i)
}

/// A Skyrim game version: `1.4.x` (VR) to `1.7.x`.
fn is_game_version(parts: &[u64]) -> bool {
    parts.len() >= 2 && parts[0] == 1 && (4..=7).contains(&parts[1])
}

fn pad(parts: &[u64], fill: u64) -> Version {
    [
        parts.first().copied().unwrap_or(fill),
        parts.get(1).copied().unwrap_or(fill),
        parts.get(2).copied().unwrap_or(fill),
    ]
}

const AT_LEAST: [&str; 11] = [
    "and later",
    "or later",
    "and higher",
    "or higher",
    "and newer",
    "or newer",
    "and up",
    "and above",
    "or above",
    "and greater",
    "or greater",
];
const AT_MOST: [&str; 8] = [
    "and earlier",
    "or earlier",
    "and older",
    "or older",
    "and below",
    "or below",
    "and lower",
    "or lower",
];

/// Game versions named in a lowercase option name.
fn tokens(lower: &str) -> Vec<Tok> {
    let b = lower.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() || (i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.')) {
            i += 1;
            continue;
        }
        let (parts, wildcard, end) = read_version(b, i);
        if !is_game_version(&parts) {
            i = end.max(i + 1);
            continue;
        }
        // `b[i]` is an ASCII digit and `end` follows ASCII: both are char boundaries.
        let before = lower[..i].trim_end();
        let after = &lower[end..];
        let rest = after.trim_start();
        let mut next = end;
        let mut bound = if wildcard || parts.len() == 2 {
            Bound::Prefix
        } else {
            Bound::Exact
        };
        if let Some(r) = rest.strip_prefix('+') {
            bound = Bound::AtLeast;
            next = lower.len() - r.len();
        } else if AT_LEAST.iter().any(|p| rest.starts_with(p)) {
            bound = Bound::AtLeast;
        } else if AT_MOST.iter().any(|p| rest.starts_with(p)) {
            bound = Bound::AtMost;
        } else if let Some(r) = ["-", "–", "—", "~", "to "]
            .iter()
            .find_map(|sep| rest.strip_prefix(sep))
        {
            let r = r.trim_start();
            let r = r.strip_prefix('v').unwrap_or(r);
            if r.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                let at = lower.len() - r.len();
                let (hi, _, hi_end) = read_version(b, at);
                if is_game_version(&hi) {
                    bound = Bound::Range(pad(&hi, u64::MAX));
                    next = hi_end;
                }
            }
        }
        if matches!(bound, Bound::Exact | Bound::Prefix) {
            if ["pre", "pre-", "before", "below", "prior to", "older than"]
                .iter()
                .any(|p| before.ends_with(p))
            {
                bound = Bound::Below;
            } else if ["up to", "until", "upto"]
                .iter()
                .any(|p| before.ends_with(p))
            {
                bound = Bound::AtMost;
            }
        }
        out.push(Tok { parts, bound });
        i = next.max(end);
    }
    out
}

fn tok_score(t: &Tok, rt: GameRt) -> i32 {
    let r = rt.v;
    let lo = pad(&t.parts, 0);
    let hi = pad(&t.parts, u64::MAX);
    let exact = t.parts.len() >= 3 && lo == r;
    match t.bound {
        Bound::Exact if exact => 100,
        Bound::Exact => -100,
        Bound::Prefix => {
            if t.parts.iter().take(3).zip(r.iter()).all(|(a, b)| a == b) {
                60
            } else {
                -100
            }
        }
        Bound::AtLeast => match r.cmp(&lo) {
            Ordering::Less => -100,
            _ if exact => 100,
            _ if lo[1] == r[1] => {
                let closeness = lo[2]
                    .saturating_mul(10)
                    .checked_div(r[2])
                    .unwrap_or(0)
                    .min(10);
                80 + closeness as i32
            }
            // «1.6.640+» on 1.7.104: written before that game version, not proven to fit.
            _ => UNPROVEN,
        },
        Bound::AtMost => {
            if exact {
                100
            } else if r <= hi {
                70
            } else {
                -100
            }
        }
        Bound::Below => {
            if r < lo {
                70
            } else {
                -100
            }
        }
        Bound::Range(top) => {
            if lo <= r && r <= top {
                if lo == r || top == r { 95 } else { 90 }
            } else {
                -100
            }
        }
    }
}

/// How well an option name fits the game: `None` when it names no game version or edition;
/// a positive score when it fits (higher = more exact), else not positive.
pub fn option_score(name: &str, rt: GameRt) -> Option<i32> {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |w: &str| words.contains(&w);
    if ["vr", "oldrim", "epic", "msstore", "gamepass", "xbox"]
        .iter()
        .any(|w| has(w))
        || lower.contains("game pass")
    {
        return Some(-100);
    }
    let (gog, steam) = (has("gog"), has("steam"));
    let toks = tokens(&lower);
    if let Some(best) = toks.iter().map(|t| tok_score(t, rt)).max() {
        let store = (gog && rt.gog) || (steam && !rt.gog);
        return Some(if best > 0 && store { best + 5 } else { best });
    }
    let ae = has("ae") || has("anniversary");
    let se = has("se") || lower.contains("special edition");
    let sse = has("sse") || has("skyrimse");
    if !(ae || se || sse || gog || steam) {
        return None;
    }
    let mut score = 0;
    // «AE» names 1.6.x; on 1.7.x it proves nothing (most 1.6 DLLs do not load there) — also
    // in a combined «Anniversary/Special Edition» / «SE/AE» name, which would otherwise score
    // 0 and let the installer's recommendation pick it on its own.
    let unproven = ae && rt.v[1] >= 7;
    if ae && !se {
        score += match rt.v[1] {
            6 => 40,
            7.. => 0,
            _ => -100,
        };
    } else if se && !ae {
        score += if rt.v[1] == 5 { 40 } else { -100 };
    } else if sse && !ae && !se {
        score += 10;
    }
    if gog {
        score += if rt.gog {
            20
        } else if steam {
            0
        } else {
            -60
        };
    } else if steam {
        score += if rt.gog { -60 } else { 10 };
    }
    Some(if unproven { score.min(UNPROVEN) } else { score })
}

fn ids(options: &[&OptionView]) -> Vec<String> {
    options.iter().map(|o| o.id.clone()).collect()
}

/// The selections for one wizard step (see the module docs); `Err` with a Russian reason when
/// a group needs the user's choice.
pub fn auto_select(step: &StepView, rt: GameRt) -> Result<StepChoice, String> {
    let mut out = StepChoice::default();
    for g in &step.groups {
        let usable: Vec<&OptionView> = g
            .options
            .iter()
            .filter(|o| o.kind != OptionType::NotUsable)
            .collect();
        let defaults: Vec<&OptionView> = g.options.iter().filter(|o| o.selected).collect();
        let forced = g.options.iter().any(|o| o.kind == OptionType::Required);
        let recommended = g
            .options
            .iter()
            .any(|o| matches!(o.kind, OptionType::Required | OptionType::Recommended));
        let single = matches!(
            g.kind,
            GroupType::SelectExactlyOne | GroupType::SelectAtMostOne
        );
        let scored: Vec<(&OptionView, Option<i32>)> = usable
            .iter()
            .map(|o| (*o, option_score(&o.name, rt)))
            .collect();
        let version_group = scored.iter().filter(|(_, s)| s.is_some()).count() >= 2;
        let by_version = single && !forced && version_group;
        let pick: Vec<String> = if by_version {
            let top = scored
                .iter()
                .filter_map(|(_, s)| *s)
                .filter(|&s| s > 0)
                .max();
            match top {
                Some(top) => {
                    let best: Vec<&OptionView> = scored
                        .iter()
                        .filter(|(_, s)| *s == Some(top))
                        .map(|(o, _)| *o)
                        .collect();
                    let chosen = match best.as_slice() {
                        [one] => *one,
                        many => match many
                            .iter()
                            .filter(|o| o.selected)
                            .collect::<Vec<_>>()
                            .as_slice()
                        {
                            [one] => **one,
                            _ => {
                                return Err(format!(
                                    "в группе «{}» к версии игры подходят несколько вариантов",
                                    g.name
                                ));
                            }
                        },
                    };
                    out.picks.push(format!("«{}» → «{}»", g.name, chosen.name));
                    vec![chosen.id.clone()]
                }
                // A recommendation of an unproven option (`gameDependency` «1.6.640 and later»
                // on 1.7.104) is no better than its name: the user decides.
                None if recommended
                    && let Some(d) = defaults
                        .iter()
                        .find(|d| option_score(&d.name, rt) == Some(UNPROVEN)) =>
                {
                    return Err(format!(
                        "в группе «{}» вариант «{}» не подтверждён для этой версии игры",
                        g.name, d.name
                    ));
                }
                // The installer's own recommendation (its gameDependency patterns).
                None if recommended && !defaults.is_empty() => {
                    for d in &defaults {
                        out.picks.push(format!(
                            "«{}» → «{}» (по рекомендации установщика)",
                            g.name, d.name
                        ));
                    }
                    ids(&defaults)
                }
                None if g.kind == GroupType::SelectAtMostOne => {
                    out.picks.push(format!(
                        "«{}» → ничего (нет варианта для этой версии игры)",
                        g.name
                    ));
                    Vec::new()
                }
                None => {
                    return Err(format!(
                        "в группе «{}» нет варианта для этой версии игры",
                        g.name
                    ));
                }
            }
        } else if matches!(
            g.kind,
            GroupType::SelectExactlyOne | GroupType::SelectAtLeastOne
        ) && !recommended
            && usable.len() >= 2
        {
            return Err(format!("в группе «{}» нужно выбрать вариант", g.name));
        } else {
            ids(&defaults)
        };
        let pick = match step.recommended.iter().find(|r| r.group_id == g.id) {
            Some(r) => with_recommended(g, pick, &r.option_ids, by_version, &mut out.picks),
            None => pick,
        };
        out.selections.insert(g.id.clone(), pick);
    }
    Ok(out)
}

/// The group's automatic selection `auto` with the step's `recommended` selection `rec` of it
/// applied (see the module docs); notes go to `notes`.
fn with_recommended(
    g: &GroupView,
    auto: Vec<String>,
    rec: &[String],
    by_version: bool,
    notes: &mut Vec<String>,
) -> Vec<String> {
    let option = |id: &str| g.options.iter().find(|o| o.id == id);
    let note = |id: &str| {
        option(id).map(|o| match &o.pick {
            Some(why) => format!("«{}» → «{}» (отмечено DXMod: {why})", g.name, o.name),
            None => format!("«{}» → «{}» (отмечено DXMod)", g.name, o.name),
        })
    };
    let single = matches!(
        g.kind,
        GroupType::SelectExactlyOne | GroupType::SelectAtMostOne
    );
    if single {
        if rec == auto.as_slice() {
            return auto;
        }
        if by_version {
            // The game version first: the option that loads on this game stays.
            if let Some(o) = rec.first().and_then(|id| option(id)) {
                notes.push(format!(
                    "«{}»: патч «{}» не отмечен — нужен вариант под версию игры",
                    g.name, o.name
                ));
            }
            return auto;
        }
        notes.extend(rec.iter().filter_map(|id| note(id)));
        return rec.to_vec();
    }
    // Multi-choice: the automatic choice plus the recommended options, in display order.
    notes.extend(
        rec.iter()
            .filter(|id| !auto.contains(id))
            .filter_map(|id| note(id)),
    );
    g.options
        .iter()
        .filter(|o| auto.contains(&o.id) || rec.contains(&o.id))
        .map(|o| o.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use doryx_install::fomod::{ModuleInfo, RecommendedGroup};

    const AE1170: GameRt = GameRt {
        v: [1, 6, 1170],
        gog: false,
    };
    const AE17: GameRt = GameRt {
        v: [1, 7, 104],
        gog: false,
    };
    const SE: GameRt = GameRt {
        v: [1, 5, 97],
        gog: false,
    };
    const GOG: GameRt = GameRt {
        v: [1, 6, 1179],
        gog: true,
    };

    /// One step with one group; `kinds[i]` is the evaluated type of option `i`.
    fn step(kind: GroupType, names: &[&str], kinds: &[OptionType], selected: &[usize]) -> StepView {
        StepView {
            module: ModuleInfo {
                name: "Test".into(),
                author: None,
                version: None,
                website: None,
                image: None,
            },
            index: 0,
            name: "Main".into(),
            groups: vec![GroupView {
                id: "s0g0".into(),
                name: "DLL".into(),
                kind,
                options: names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| OptionView {
                        id: format!("s0g0o{i}"),
                        name: n.to_string(),
                        description: String::new(),
                        image: None,
                        kind: kinds.get(i).copied().unwrap_or(OptionType::Optional),
                        selected: selected.contains(&i),
                        disabled: false,
                        hints: Vec::new(),
                        pick: None,
                    })
                    .collect(),
            }],
            can_back: false,
            is_last: true,
            recommended: Vec::new(),
        }
    }

    fn pick(s: &StepView, rt: GameRt) -> Result<Vec<String>, String> {
        auto_select(s, rt).map(|c| c.selections["s0g0"].clone())
    }

    /// Option names of real FOMODs (Race Compatibility SKSE 2.5.8, ENB Lights For Effect
    /// Shaders 2.3.0, Main Menu Video 1.4.0 — the CommonLibSSE-NG template po3's mods use too).
    const RACE_COMPAT: [&str; 4] = [
        "SSE v1.7.99+ (\"Anniversary Edition\")",
        "SSE v1.6.1170/1.6.1179(GOG) (\"Anniversary Edition\")",
        "SSE v1.5.97 (\"Special Edition\")",
        "VR v1.4.15.1",
    ];
    const ENB_LIGHTS: [&str; 3] = [
        "SSE/AE v1.7.104+ (\"Anniversary/Special Edition\")",
        "SSE/AE v1.6.1170 (\"Anniversary/Special Edition\")",
        "SSE v1.5.97 (\"Special Edition\")",
    ];
    /// The variants the starter-pack notes list for po3's Tweaks / KID / BOS.
    const PO3: [&str; 4] = [
        "SE 1.5.97",
        "SE-AE 1.6.1170",
        "GOG 1.6.1179",
        "SE-AE 1.7.99+",
    ];

    #[test]
    fn version_groups_pick_the_runtime_option() {
        use GroupType::SelectExactlyOne as One;
        // MO2 would preselect the first option (no recommendations in the XML).
        let s = step(One, &RACE_COMPAT, &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, GOG).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, AE17).unwrap(), ["s0g0o0"]);
        assert_eq!(pick(&s, SE).unwrap(), ["s0g0o2"]);
        let c = auto_select(&s, AE1170).unwrap();
        assert_eq!(
            c.picks,
            ["«DLL» → «SSE v1.6.1170/1.6.1179(GOG) (\"Anniversary Edition\")»"]
        );

        let s = step(One, &PO3, &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, GOG).unwrap(), ["s0g0o2"]);
        assert_eq!(pick(&s, AE17).unwrap(), ["s0g0o3"]);
        assert_eq!(pick(&s, SE).unwrap(), ["s0g0o0"]);

        let s = step(One, &ENB_LIGHTS, &[], &[0]);
        assert_eq!(pick(&s, AE17).unwrap(), ["s0g0o0"]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, SE).unwrap(), ["s0g0o2"]);
        // GOG 1.6.1179 is in no name: without a recommendation that needs the user…
        assert!(pick(&s, GOG).unwrap_err().contains("нет варианта"));
        // …but the real XML recommends the 1.6.1170 option for 1.6.1179 (gameDependency
        // 1.6.1170 → Recommended), and that is kept.
        let s = step(
            One,
            &ENB_LIGHTS,
            &[
                OptionType::Optional,
                OptionType::Recommended,
                OptionType::Optional,
            ],
            &[1],
        );
        assert_eq!(pick(&s, GOG).unwrap(), ["s0g0o1"]);
        assert!(auto_select(&s, GOG).unwrap().picks[0].contains("по рекомендации установщика"));
        // A name match beats a recommendation of another version.
        let s = step(
            One,
            &RACE_COMPAT,
            &[
                OptionType::Recommended,
                OptionType::Optional,
                OptionType::Optional,
                OptionType::Optional,
            ],
            &[0],
        );
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        // A NotUsable option is never picked.
        let s = step(
            One,
            &PO3,
            &[OptionType::Optional, OptionType::NotUsable],
            &[0],
        );
        assert!(pick(&s, AE1170).is_err());
    }

    #[test]
    fn edition_words_and_ranges() {
        use GroupType::{SelectAtMostOne as AtMost, SelectExactlyOne as One};
        let s = step(One, &["Skyrim SE", "Skyrim AE"], &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, SE).unwrap(), ["s0g0o0"]);
        let s = step(One, &["SSE", "VR"], &[], &[1]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        let s = step(One, &["Steam", "GOG"], &[], &[0]);
        assert_eq!(pick(&s, GOG).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        let s = step(One, &["1.6.318–1.7.104 (Steam)", "1.5.97"], &[], &[1]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        assert_eq!(pick(&s, SE).unwrap(), ["s0g0o1"]);
        let s = step(One, &["AE (1.6.629.0 and later)", "SE (1.5.97)"], &[], &[1]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        // The closer of two «and later» options.
        let s = step(One, &["AE 1.6.353+", "AE 1.6.640+"], &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        // Two equally good options and no default between them: manual.
        let s = step(
            One,
            &["AE build A 1.6.1170", "AE build B 1.6.1170"],
            &[],
            &[],
        );
        assert!(pick(&s, AE1170).unwrap_err().contains("несколько"));
        // «At most one» with nothing for this game: nothing.
        let s = step(AtMost, &["SE 1.5.97 patch", "VR patch"], &[], &[]);
        assert_eq!(pick(&s, AE1170).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn minor_versions_are_not_crossed() {
        use GroupType::SelectExactlyOne as One;
        // 1.7.104: an «and later» bound from 1.6 and a bare «AE» are not proof: manual.
        let s = step(One, &["AE 1.6.640+", "SE 1.5.97"], &[], &[0]);
        assert!(pick(&s, AE17).unwrap_err().contains("нет варианта"));
        let s = step(One, &["SE", "AE"], &[], &[0]);
        assert!(pick(&s, AE17).unwrap_err().contains("нет варианта"));
        let s = step(One, &["Skyrim SE", "Skyrim AE (Steam)"], &[], &[1]);
        assert!(pick(&s, AE17).is_err());
        let s = step(One, &["AE (1.6.629.0 and later)", "SE (1.5.97)"], &[], &[0]);
        assert!(pick(&s, AE17).is_err());
        // The installer recommending the unproven option does not change that…
        let s = step(
            One,
            &["AE 1.6.640+", "SE 1.5.97"],
            &[OptionType::Recommended, OptionType::Optional],
            &[0],
        );
        assert!(pick(&s, AE17).unwrap_err().contains("не подтверждён"));
        // …while on 1.6.1170 that recommendation agrees with the name.
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        // A 1.7 option still wins on 1.7.104.
        let s = step(One, &["AE 1.6.640+", "AE 1.7.99+", "SE 1.5.97"], &[], &[0]);
        assert_eq!(pick(&s, AE17).unwrap(), ["s0g0o1"]);
        // 1.6.1170 unchanged: an exact 1.6.1170 wins, «1.6.640+» is acceptable, «AE» fits.
        let s = step(One, &["AE 1.6.640+", "SE 1.5.97"], &[], &[1]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        let s = step(One, &["AE 1.6.640+", "AE 1.6.1170", "SE 1.5.97"], &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        let s = step(One, &["SE", "AE"], &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, GOG).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, SE).unwrap(), ["s0g0o0"]);
        // Scores.
        assert_eq!(option_score("AE 1.6.640+", AE17), Some(UNPROVEN));
        assert_eq!(option_score("AE", AE17), Some(UNPROVEN));
        assert_eq!(option_score("Skyrim AE Steam", AE17), Some(UNPROVEN));
        assert_eq!(option_score("Anniversary Edition", AE17), Some(UNPROVEN));
        assert_eq!(option_score("Anniversary/Special Edition", AE17), Some(UNPROVEN));
        assert_eq!(option_score("SE/AE", AE17), Some(UNPROVEN));
        assert!(option_score("AE 1.6.640+", AE1170).unwrap() > 80);
        assert_eq!(option_score("AE", AE1170), Some(40));
        // Across 1.5 → 1.6 as well (same rule).
        assert_eq!(option_score("SSE 1.5.97+", AE1170), Some(UNPROVEN));
    }

    #[test]
    fn a_combined_se_ae_name_is_unproven_on_1_7() {
        use GroupType::SelectExactlyOne as One;
        // The installer recommends the combined option (its gameDependency was written for 1.6).
        let names = ["Anniversary/Special Edition", "Skyrim VR"];
        let s = step(One, &names, &[OptionType::Recommended, OptionType::Optional], &[0]);
        // 1.7.104: not proof that the DLL loads there — the user decides.
        let e = pick(&s, AE17).unwrap_err();
        assert!(e.contains("не подтверждён") && e.contains("Anniversary/Special Edition"), "{e}");
        // 1.6.1170: the recommendation stands (0 is no mismatch there).
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        assert_eq!(option_score("Anniversary/Special Edition", AE1170), Some(0));
        // ENB Lights for Effect Shaders 2.3.0 (real names): the numbers decide on both, as the
        // real test confirmed for 1.6.1170.
        let s = step(One, &ENB_LIGHTS, &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        assert_eq!(
            auto_select(&s, AE1170).unwrap().picks,
            ["«DLL» → «SSE/AE v1.6.1170 (\"Anniversary/Special Edition\")»"]
        );
        assert_eq!(pick(&s, AE17).unwrap(), ["s0g0o0"]);
        // With the same names recommended by the installer: still the number on each runtime.
        let s = step(
            One,
            &ENB_LIGHTS,
            &[OptionType::Optional, OptionType::Recommended, OptionType::Optional],
            &[1],
        );
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        assert_eq!(pick(&s, AE17).unwrap(), ["s0g0o0"]);
        // A combined name next to a 1.7 option on 1.7.104: the 1.7 option wins.
        let s = step(One, &["Anniversary/Special Edition", "AE 1.7.99+"], &[OptionType::Recommended], &[0]);
        assert_eq!(pick(&s, AE17).unwrap(), ["s0g0o1"]);
    }

    #[test]
    fn groups_without_versions() {
        use GroupType::{SelectAll, SelectAny, SelectAtLeastOne, SelectExactlyOne as One};
        // No recommendation, several options: the user's choice.
        let s = step(One, &["1K", "2K"], &[], &[0]);
        assert!(pick(&s, AE1170).unwrap_err().contains("нужно выбрать"));
        let s = step(SelectAtLeastOne, &["Body A", "Body B"], &[], &[0]);
        assert!(pick(&s, AE1170).is_err());
        // A recommendation decides; extras stay as the installer shows them.
        let s = step(
            One,
            &["1K", "2K"],
            &[OptionType::Optional, OptionType::Recommended],
            &[1],
        );
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o1"]);
        let s = step(
            SelectAny,
            &["PDB files", "Extra"],
            &[OptionType::Recommended],
            &[0],
        );
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        let s = step(SelectAll, &["Core"], &[OptionType::Required], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        let s = step(One, &["Only one"], &[], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
    }

    const WHY: &str = "патч для ваших модов: Alpha Armor и Beta Blades";

    /// Marks option `i` of the step's group as a patch pick and derives `recommended` the way
    /// the install helper does.
    fn with_pick(mut s: StepView, picks: &[usize]) -> StepView {
        for &i in picks {
            s.groups[0].options[i].pick = Some(WHY.into());
        }
        s.recommended = crate::helper::autotick::step_recommended(&s);
        s
    }

    #[test]
    fn recommended_patches_on_top_of_the_automatic_choice() {
        use GroupType::{SelectAny, SelectAtMostOne as AtMost, SelectExactlyOne as One};
        // Multi-choice: the installer's defaults plus the patch.
        let s = with_pick(step(SelectAny, &["PDB files", "Alpha + Beta", "Extra"], &[OptionType::Recommended], &[0]), &[1]);
        assert_eq!(s.recommended, [RecommendedGroup { group_id: "s0g0".into(), option_ids: vec!["s0g0o0".into(), "s0g0o1".into()] }]);
        let c = auto_select(&s, AE1170).unwrap();
        assert_eq!(c.selections["s0g0"], ["s0g0o0", "s0g0o1"]);
        assert_eq!(c.picks, [format!("«DLL» → «Alpha + Beta» (отмечено DXMod: {WHY})")]);
        // Single choice without versions: the patch replaces the installer's default.
        let s = with_pick(step(One, &["No patch", "Alpha + Beta"], &[OptionType::Recommended], &[0]), &[1]);
        let c = auto_select(&s, AE1170).unwrap();
        assert_eq!(c.selections["s0g0"], ["s0g0o1"]);
        assert_eq!(c.picks.len(), 1);
        let s = with_pick(step(AtMost, &["Alpha + Beta", "Other"], &[], &[]), &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
        // A version group: the option for the game version stays (1.6.1170 → option 1), the patch
        // on the SE option is not ticked, and the notes say so.
        let s = with_pick(step(One, &RACE_COMPAT, &[], &[0]), &[2]);
        assert_eq!(s.recommended[0].option_ids, ["s0g0o2"]);
        let c = auto_select(&s, AE1170).unwrap();
        assert_eq!(c.selections["s0g0"], ["s0g0o1"]);
        assert_eq!(c.picks.len(), 2, "{:?}", c.picks);
        assert!(c.picks[1].contains("не отмечен") && c.picks[1].contains("версию игры"), "{:?}", c.picks);
        // …and when the patch is the version option itself, nothing changes.
        let s = with_pick(step(One, &RACE_COMPAT, &[], &[0]), &[1]);
        let c = auto_select(&s, AE1170).unwrap();
        assert_eq!(c.selections["s0g0"], ["s0g0o1"]);
        assert_eq!(c.picks.len(), 1, "{:?}", c.picks);
        // A group that needs the user's choice still needs it: a pick never decides it alone.
        let s = with_pick(step(One, &["1K", "2K Alpha + Beta"], &[], &[0]), &[1]);
        assert!(!s.recommended.is_empty());
        assert!(pick(&s, AE1170).unwrap_err().contains("нужно выбрать"));
        // A group not listed in `recommended` keeps the automatic choice.
        let s = step(SelectAny, &["PDB files", "Alpha + Beta"], &[OptionType::Recommended], &[0]);
        assert_eq!(pick(&s, AE1170).unwrap(), ["s0g0o0"]);
    }

    #[test]
    fn scores() {
        assert_eq!(option_score("Main files", AE1170), None);
        assert_eq!(option_score("Textures 2K", AE1170), None);
        assert_eq!(option_score("Version 2.0", AE1170), None);
        assert_eq!(option_score("SKSE Plugin 1.2.3", AE1170), None);
        assert_eq!(option_score("VR v1.4.15.1", AE1170), Some(-100));
        assert_eq!(
            option_score("SSE v1.6.1170/1.6.1179(GOG)", AE1170),
            Some(100)
        );
        assert_eq!(option_score("SSE v1.6.1170/1.6.1179(GOG)", GOG), Some(105));
        assert!(option_score("SSE v1.7.99+", AE17).unwrap() > 80);
        assert!(option_score("SSE v1.7.99+", AE1170).unwrap() < 0);
        assert!(option_score("1.6.x", AE1170).unwrap() > 0);
        assert!(option_score("pre-1.6.629 (SE)", SE).unwrap() > 0);
        assert!(option_score("up to 1.6.353", AE1170).unwrap() < 0);
        assert!(option_score("Anniversary/Special Edition", AE1170) == Some(0));
    }
}
