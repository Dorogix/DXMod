//! «Карта клавиш»: the conflict engine (design note §3.3, §1.4), free keys (§3.4), the
//! «возможно, клавиша» heuristic (§1.2), the script flags of the «невидимые» list (§1.1) and the
//! Russian names of the game's own events (§8).
//!
//! Two bindings **collide** when all hold: a different owner (or one owner, two actions), both
//! active, the same chord (device, code, modifier set), overlapping contexts (`global` overlaps
//! everything, `unknown` overlaps `gameplay`, `menu` every menu kind), and neither is a held
//! modifier (`trigger = modifier`). Severity: `conflict` (red) between two mod bindings read
//! exactly or by the schema; `overlap` (amber) with a game control, when one side is only a
//! guess or its context unknown, and for a plain press of a key another binding uses with
//! modifiers (most SKSE plugins do not check Shift / Ctrl / Alt); `info` when it would collide
//! but a side is switched off. The game against itself is never reported.

use std::collections::{BTreeSet, HashMap};

use crate::keys::{self, Block, Chord, Device};
use crate::keymap_schema::Trigger;

/// How sure DXMod is of a binding (contract `KeyReliability`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Reliability {
    Exact,
    Schema,
    Possible,
    SaveDefault,
}

impl Reliability {
    pub fn as_str(self) -> &'static str {
        match self {
            Reliability::Exact => "exact",
            Reliability::Schema => "schema",
            Reliability::Possible => "possible",
            Reliability::SaveDefault => "save-default",
        }
    }
}

/// A binding as the engine sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct EBinding {
    pub id: String,
    /// Who it belongs to (compared case-insensitively); the game is «Игра».
    pub owner: String,
    pub action: String,
    pub game: bool,
    pub chords: Vec<Chord>,
    pub trigger: Trigger,
    pub contexts: Vec<String>,
    pub active: bool,
    /// Russian, when not active.
    pub inactive_reason: Option<String>,
    pub reliability: Reliability,
    /// The game's English event name (for «Игра тоже использует…»).
    pub event: Option<String>,
    /// A key other than Ctrl / Shift / Alt held with it (Wheeler's `toggleWheelModifier` on a
    /// mouse button): it collides only with bindings that hold the same key.
    pub held: Option<u32>,
    /// The game event whose key this binding uses by design (`followsGame`, a table entry with
    /// `gameEvent`): never an overlap with that event itself.
    pub follows: Option<String>,
}

/// Contract `KeyConflictSeverity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    Conflict,
    Overlap,
    Info,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Conflict => "conflict",
            Severity::Overlap => "overlap",
            Severity::Info => "info",
        }
    }
}

/// Why an `overlap` / `info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Reason {
    Mods,
    Game,
    Unsure,
    Modifiers,
    Inactive,
}

/// One conflict (a group of bindings on one chord).
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub id: String,
    pub chord: Chord,
    pub contexts: Vec<String>,
    pub severity: Severity,
    pub reason: Reason,
    /// Binding ids, sorted.
    pub bindings: Vec<String>,
    /// Russian.
    pub text: String,
}

const MENU_KINDS: [&str; 6] = ["inventory", "favorites", "magic", "map", "mcm", "dialogue"];

/// The shared context of two contexts, or `None` when they do not overlap.
pub fn context_overlap(a: &str, b: &str) -> Option<String> {
    let pick = |s: &str| Some(s.to_string());
    if a == b {
        return pick(a);
    }
    match (a, b) {
        ("global", x) | (x, "global") => pick(x),
        ("unknown", "gameplay") | ("gameplay", "unknown") => pick("gameplay"),
        ("menu", x) | (x, "menu") if MENU_KINDS.contains(&x) => pick(x),
        _ => None,
    }
}

/// The contexts two lists share (sorted, deduplicated).
pub fn shared_contexts(a: &[String], b: &[String]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for x in a {
        for y in b {
            if let Some(c) = context_overlap(x, y) {
                out.insert(c);
            }
        }
    }
    out.into_iter().collect()
}

/// Russian «где»: «в мире», «в меню»…
pub fn context_label(c: &str) -> &'static str {
    match c {
        "gameplay" => "в мире",
        "global" => "везде, даже в меню",
        "menu" => "в меню",
        "inventory" => "в инвентаре",
        "favorites" => "в избранном",
        "magic" => "в меню магии",
        "map" => "на карте",
        "console" => "в консоли",
        "mcm" => "в MCM",
        "dialogue" => "в диалоге",
        "wheel" => "в колесе Wheeler",
        "photo" => "в фоторежиме",
        "scene" => "в сцене OStim",
        "furniture" => "в кровати",
        "other" => "в особом режиме",
        _ => "где — неизвестно",
    }
}

fn plural(n: usize, forms: [&str; 3]) -> String {
    let (m10, m100) = (n % 10, n % 100);
    let f = if m10 == 1 && m100 != 11 {
        forms[0]
    } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
        forms[1]
    } else {
        forms[2]
    };
    format!("{n} {f}")
}

/// FNV-1a 64 as 16 hex digits.
fn fnv_hex(parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.as_bytes().iter().chain(std::iter::once(&0u8)) {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// The id of a conflict: the chord plus the sorted binding ids (an ignore lasts until one of
/// them changes).
pub fn conflict_id(chord: Chord, bindings: &[String]) -> String {
    let c = format!("{}:{}", chord.code, chord.mods);
    let mut parts: Vec<&str> = vec![c.as_str()];
    parts.extend(bindings.iter().map(String::as_str));
    fnv_hex(&parts)
}

fn same_owner(a: &EBinding, b: &EBinding) -> bool {
    a.owner.eq_ignore_ascii_case(&b.owner) || (a.game && b.game)
}

/// A pair that collides: (severity, reason, the chord of the group, shared contexts).
fn pair(a: &EBinding, ca: Chord, b: &EBinding, cb: Chord) -> Option<(Severity, Reason, Chord, Vec<String>)> {
    if a.game && b.game {
        return None;
    }
    if same_owner(a, b) && a.action.eq_ignore_ascii_case(&b.action) {
        return None;
    }
    if a.trigger == Trigger::Modifier || b.trigger == Trigger::Modifier || a.held != b.held {
        return None;
    }
    let follows = |g: &EBinding, m: &EBinding| {
        g.game && m.follows.as_deref().is_some_and(|f| g.event.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(f)))
    };
    if follows(a, b) || follows(b, a) {
        return None;
    }
    if ca.code != cb.code || Device::of(ca.code).is_none() {
        return None;
    }
    let shared = shared_contexts(&a.contexts, &b.contexts);
    if shared.is_empty() {
        return None;
    }
    let (chord, modifiers) = if ca.mods == cb.mods {
        (ca, false)
    } else if ca.mods == 0 || cb.mods == 0 {
        // A plain press of a key the other side uses with modifiers: the plain one fires on
        // the modified chord too — most SKSE plugins do not check Shift / Ctrl / Alt, and the
        // game's own plain events fire with them held (§3.3; the game's side counts too: a mod
        // on PrtSc vs the game's Ctrl+PrtSc). A mod's own plain key and its modified variant
        // are its design.
        if same_owner(a, b) {
            return None;
        }
        (if ca.mods != 0 { ca } else { cb }, true)
    } else {
        return None;
    };
    if !a.active || !b.active {
        return Some((Severity::Info, Reason::Inactive, chord, shared));
    }
    let (sev, reason) = if modifiers {
        (Severity::Overlap, Reason::Modifiers)
    } else if a.game || b.game {
        (Severity::Overlap, Reason::Game)
    } else if a.reliability == Reliability::Possible
        || b.reliability == Reliability::Possible
        || a.contexts.iter().chain(&b.contexts).any(|c| c == "unknown")
    {
        (Severity::Overlap, Reason::Unsure)
    } else {
        (Severity::Conflict, Reason::Mods)
    };
    Some((sev, reason, chord, shared))
}

fn find(p: &mut [usize], x: usize) -> usize {
    let mut r = x;
    while p.get(r).copied().is_some_and(|q| q != r) {
        r = p[r];
    }
    let mut y = x;
    while p.get(y).copied().is_some_and(|q| q != r) {
        let n = p[y];
        p[y] = r;
        y = n;
    }
    r
}

/// The Russian name of a game event, else the English one.
pub fn game_event_ru(event: &str) -> String {
    let t: &[(&str, &str)] = &[
        ("Forward", "Вперёд"),
        ("Back", "Назад"),
        ("Strafe Left", "Шаг влево"),
        ("Strafe Right", "Шаг вправо"),
        ("Move", "Движение"),
        ("Look", "Обзор"),
        ("Activate", "Действие"),
        ("Left Attack/Block", "Атака / блок левой рукой"),
        ("Right Attack/Block", "Атака / блок правой рукой"),
        ("Dual Attack", "Атака двумя руками"),
        ("Force Release", "Отпустить"),
        ("Pause", "Пауза"),
        ("Ready Weapon", "Достать оружие"),
        ("Tween Menu", "Меню персонажа"),
        ("Toggle POV", "Вид от 1-го / 3-го лица"),
        ("Zoom Out", "Отдалить камеру"),
        ("Zoom In", "Приблизить камеру"),
        ("Jump", "Прыжок"),
        ("Sprint", "Рывок"),
        ("Shout", "Крик"),
        ("Sneak", "Красться"),
        ("Run", "Бег"),
        ("Toggle Always Run", "Всегда бежать"),
        ("Auto-Move", "Автобег"),
        ("Favorites", "Избранное"),
        ("Hotkey1", "Быстрая клавиша 1"),
        ("Hotkey2", "Быстрая клавиша 2"),
        ("Hotkey3", "Быстрая клавиша 3"),
        ("Hotkey4", "Быстрая клавиша 4"),
        ("Hotkey5", "Быстрая клавиша 5"),
        ("Hotkey6", "Быстрая клавиша 6"),
        ("Hotkey7", "Быстрая клавиша 7"),
        ("Hotkey8", "Быстрая клавиша 8"),
        ("Quicksave", "Быстрое сохранение"),
        ("Quickload", "Быстрая загрузка"),
        ("Wait", "Ожидание"),
        ("Journal", "Дневник"),
        ("Screenshot", "Снимок экрана"),
        ("Multi-Screenshot", "Серия снимков"),
        ("Console", "Консоль"),
        ("CameraPath", "Путь камеры"),
        ("Quick Inventory", "Инвентарь"),
        ("Quick Magic", "Магия"),
        ("Quick Stats", "Навыки"),
        ("Quick Map", "Карта"),
        ("Accept", "Принять"),
        ("Cancel", "Отмена"),
        ("Up", "Вверх"),
        ("Down", "Вниз"),
        ("Left", "Влево"),
        ("Right", "Вправо"),
        ("PageUp", "Страница вверх"),
        ("PageDown", "Страница вниз"),
        ("NextFocus", "Следующее поле"),
        ("PreviousFocus", "Предыдущее поле"),
        ("Item Zoom", "Приблизить предмет"),
        ("Rotate", "Повернуть"),
        ("Left Equip", "Взять в левую руку"),
        ("Right Equip", "Взять в правую руку"),
        ("Toggle Favorite", "В избранное"),
        ("Drop Item", "Выбросить"),
        ("Give", "Отдать"),
        ("Take All", "Взять всё"),
        ("Local Map", "Местная карта"),
        ("Player Position", "Где я"),
        ("Map Look Mode", "Обзор карты"),
        ("Open Recently Added", "Недавние предметы"),
    ];
    t.iter()
        .find(|(e, _)| e.eq_ignore_ascii_case(event.trim()))
        .map_or_else(|| event.to_string(), |(_, r)| r.to_string())
}

fn ctx_text(contexts: &[String]) -> String {
    contexts.iter().map(|c| context_label(c)).collect::<Vec<_>>().join(", ")
}

fn group_text(sev: Severity, reason: Reason, chord: Chord, contexts: &[String], members: &[&EBinding]) -> String {
    let key = chord.label();
    let ctx = ctx_text(contexts);
    let names = |list: &[&EBinding]| {
        list.iter()
            .map(|b| format!("«{}» ({})", b.action, b.owner))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match (sev, reason) {
        (Severity::Conflict, _) => {
            let mut owners: Vec<String> = members.iter().map(|b| b.owner.to_lowercase()).collect();
            owners.sort();
            owners.dedup();
            if owners.len() == 1 {
                let owner = members.first().map_or("", |b| b.owner.as_str());
                format!(
                    "Конфликт: {key} {ctx} у мода «{owner}» назначена сразу {} — сработают все. Переназначьте лишние.",
                    plural(members.len(), ["действию", "действиям", "действиям"])
                )
            } else {
                format!(
                    "Конфликт: {key} {ctx} назначена сразу {} — при нажатии может сработать каждый из них: {}. Переназначьте лишние.",
                    plural(owners.len(), ["моду", "модам", "модам"]),
                    names(members)
                )
            }
        }
        (_, Reason::Game) => {
            let game: Vec<String> = members
                .iter()
                .filter(|b| b.game)
                .map(|b| {
                    let e = b.event.clone().unwrap_or_else(|| b.action.clone());
                    let ru = game_event_ru(&e);
                    if ru == e { format!("«{e}»") } else { format!("«{ru}» ({e})") }
                })
                .collect();
            let mods: Vec<&EBinding> = members.iter().copied().filter(|b| !b.game).collect();
            format!(
                "Игра тоже использует {key} {ctx}: {}. Это пересекается с {}. Если мод задуман так (например, уворот на клавише рывка), всё в порядке.",
                game.join(", "),
                names(&mods)
            )
        }
        (_, Reason::Modifiers) => {
            let plain: Vec<&EBinding> = members.iter().copied().filter(|b| b.chords.iter().any(|c| c.code == chord.code && c.mods == 0)).collect();
            let with: Vec<&EBinding> = members.iter().copied().filter(|b| b.chords.contains(&chord)).collect();
            let why = match (plain.iter().any(|b| b.game), plain.iter().any(|b| !b.game)) {
                (true, false) => "игра срабатывает на свои клавиши и при зажатых Shift / Ctrl / Alt",
                (true, true) => "игра и большинство SKSE-плагинов не проверяют Shift / Ctrl / Alt",
                _ => "большинство SKSE-плагинов не проверяют Shift / Ctrl / Alt",
            };
            format!("{} без модификатора у {} сработает и при {key} у {}: {why}.", keys::label(chord.code), names(&plain), names(&with))
        }
        (_, Reason::Unsure) => format!(
            "{key} {ctx} пересекается: {}. Один из модов прочитан не точно (догадка DXMod или неизвестно, где действует клавиша) — проверьте в игре.",
            names(members)
        ),
        (_, Reason::Inactive) => {
            let off: Vec<String> = members
                .iter()
                .filter(|b| !b.active)
                .map(|b| format!("«{}» ({}): {}", b.action, b.owner, b.inactive_reason.clone().unwrap_or_else(|| "выключена".into())))
                .collect();
            format!(
                "{key} {ctx}: {} пересеклись бы, но клавиша выключена в настройках мода — {}.",
                names(members),
                off.join("; ")
            )
        }
        (_, Reason::Mods) => format!("{key} {ctx}: {}.", names(members)),
    }
}

/// Every conflict of `bindings` (copies and «возможно» candidates that were not confirmed must
/// not be passed). Sorted: severity, then chord.
pub fn resolve(bindings: &[EBinding]) -> Vec<Conflict> {
    // Bindings by key code.
    let mut by_code: HashMap<u32, Vec<(usize, Chord)>> = HashMap::new();
    for (i, b) in bindings.iter().enumerate() {
        for &c in &b.chords {
            let list = by_code.entry(c.code).or_default();
            if !list.contains(&(i, c)) {
                list.push((i, c));
            }
        }
    }
    // Pairs, grouped by (chord, severity); a group's reason is its strongest (the game first).
    type Key = (Chord, Severity);
    type Pair = (usize, usize, Vec<String>, Reason);
    let mut groups: HashMap<Key, Vec<Pair>> = HashMap::new();
    let mut codes: Vec<&u32> = by_code.keys().collect();
    codes.sort();
    for code in codes {
        let Some(list) = by_code.get(code) else { continue };
        for (x, &(i, ci)) in list.iter().enumerate() {
            for &(j, cj) in list.iter().skip(x + 1) {
                if i == j {
                    continue;
                }
                let (Some(a), Some(b)) = (bindings.get(i), bindings.get(j)) else { continue };
                if let Some((sev, reason, chord, shared)) = pair(a, ci, b, cj) {
                    groups.entry((chord, sev)).or_default().push((i, j, shared, reason));
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut keys_sorted: Vec<Key> = groups.keys().copied().collect();
    keys_sorted.sort();
    for k in keys_sorted {
        let Some(pairs) = groups.get(&k) else { continue };
        // Connected components of the pairs.
        let mut idx: Vec<usize> = pairs.iter().flat_map(|(i, j, _, _)| [*i, *j]).collect();
        idx.sort();
        idx.dedup();
        let pos = |x: usize| idx.binary_search(&x).unwrap_or(0);
        let mut parent: Vec<usize> = (0..idx.len()).collect();
        for (i, j, _, _) in pairs {
            let (a, b) = (find(&mut parent, pos(*i)), find(&mut parent, pos(*j)));
            if a != b {
                parent[a] = b;
            }
        }
        type Comp = (BTreeSet<usize>, BTreeSet<String>, BTreeSet<Reason>);
        let mut comps: HashMap<usize, Comp> = HashMap::new();
        for (i, j, shared, reason) in pairs {
            let r = find(&mut parent, pos(*i));
            let e = comps.entry(r).or_default();
            e.0.insert(*i);
            e.0.insert(*j);
            e.1.extend(shared.iter().cloned());
            e.2.insert(*reason);
        }
        let mut comps: Vec<Comp> = comps.into_values().collect();
        comps.sort_by(|a, b| a.0.iter().next().cmp(&b.0.iter().next()));
        let (chord, sev) = k;
        for (members, ctx, reasons) in comps {
            let reason = [Reason::Mods, Reason::Game, Reason::Modifiers, Reason::Unsure, Reason::Inactive]
                .into_iter()
                .find(|r| reasons.contains(r))
                .unwrap_or(Reason::Unsure);
            let list: Vec<&EBinding> = members.iter().filter_map(|i| bindings.get(*i)).collect();
            let mut ids: Vec<String> = list.iter().map(|b| b.id.clone()).collect();
            ids.sort();
            let contexts: Vec<String> = ctx.into_iter().collect();
            out.push(Conflict {
                id: conflict_id(chord, &ids),
                chord,
                text: group_text(sev, reason, chord, &contexts, &list),
                contexts,
                severity: sev,
                reason,
                bindings: ids,
            });
        }
    }
    // An amber group says nothing new when its bindings already clash on the same key in red:
    // every binding of it is in a red group of that key code (any modifiers, each binding in any
    // of them) and one of those red groups holds every mod of the amber group. Mods A and B with
    // `F1` and `Shift+F1` each: red F1 {a1, b1} and Shift+F1 {a2, b2}; the amber «plain F1 on
    // Shift+F1» {a1, b2} and {b1, a2} repeats them. A on F1 against C on Shift+F1 stays when A
    // is red only with B and C only with D: that A's F1 fires on C's chord is news.
    let owner_of: HashMap<&str, String> = bindings.iter().map(|b| (b.id.as_str(), b.owner.to_ascii_lowercase())).collect();
    let owners = |ids: &[String]| -> BTreeSet<String> { ids.iter().filter_map(|i| owner_of.get(i.as_str()).cloned()).collect() };
    let red: Vec<(u32, Vec<String>, BTreeSet<String>)> = out
        .iter()
        .filter(|c| c.severity == Severity::Conflict)
        .map(|c| (c.chord.code, c.bindings.clone(), owners(&c.bindings)))
        .collect();
    out.retain(|c| {
        if c.severity != Severity::Overlap {
            return true;
        }
        let same_key: Vec<&(u32, Vec<String>, BTreeSet<String>)> = red.iter().filter(|r| r.0 == c.chord.code).collect();
        let each_red = c.bindings.iter().all(|b| same_key.iter().any(|r| r.1.contains(b)));
        let mods = owners(&c.bindings);
        !(each_red && same_key.iter().any(|r| mods.is_subset(&r.2)))
    });
    out.sort_by(|a, b| (a.severity, a.chord, &a.bindings).cmp(&(b.severity, b.chord, &b.bindings)));
    out
}

/// Keys never suggested: modifiers, Esc / Enter / Tab / Space / Backspace / Caps, Win / Apps,
/// the keys the OS may swallow, NumLock and the ISO key.
fn suggestable(code: u32, tkl: bool) -> bool {
    match keys::block(code) {
        Some(Block::Function | Block::Number | Block::Navigation) => true,
        Some(Block::Main) => code != 0x56,
        Some(Block::Numpad) => !tkl && code != 0x45,
        Some(Block::Mouse) => (258..=263).contains(&code),
        Some(Block::Gamepad) => true,
        _ => false,
    }
}

/// Free keys for a binding: no active binding uses the code (with any modifiers) in a context
/// that overlaps `contexts`; the same device as `current`, the same keyboard block first, then
/// the nearest in table order. `tkl`: never the numpad.
pub fn free_keys(bindings: &[EBinding], self_id: &str, current: Option<Chord>, contexts: &[String], device: Device, tkl: bool, limit: usize) -> Vec<Chord> {
    let taken = |code: u32| {
        bindings.iter().any(|b| {
            b.id != self_id
                && b.active
                && b.trigger != Trigger::Modifier
                && b.chords.iter().any(|c| c.code == code)
                && !shared_contexts(&b.contexts, contexts).is_empty()
        })
    };
    let order: Vec<u32> = keys::all_codes().collect();
    let at = |c: u32| order.iter().position(|x| *x == c).unwrap_or(0) as i64;
    let cur_block = current.and_then(|c| keys::block(c.code));
    let cur_at = current.map_or(0, |c| at(c.code));
    let mut cands: Vec<u32> = order
        .iter()
        .copied()
        .filter(|c| Device::of(*c) == Some(device) && suggestable(*c, tkl) && Some(*c) != current.map(|x| x.code) && !taken(*c))
        .collect();
    cands.sort_by_key(|c| (keys::block(*c) != cur_block || cur_block.is_none(), (at(*c) - cur_at).abs(), *c));
    cands.into_iter().take(limit).map(Chord::key).collect()
}

/// The «возможно, клавиша» rule (§1.2, strict): a key-like setting name (not `b…` / `f…`
/// Hungarian bools / floats), a value that reads as a key (an integer 0–281 or -1, hex, a key
/// name, a `+` combo, or empty).
pub fn looks_like_key(section: &str, key: &str, value: &str) -> bool {
    let k = key.trim();
    let n = k.to_ascii_lowercase();
    let mut ch = k.chars();
    if let (Some(a), Some(b)) = (ch.next(), ch.next())
        && matches!(a, 'b' | 'f')
        && b.is_ascii_uppercase()
    {
        return false;
    }
    if ["keyword", "keyframe", "monkey", "turkey", "whiskey", "keepalive", "keysize"].iter().any(|x| n.contains(x)) {
        return false;
    }
    let s = section.trim().to_ascii_lowercase();
    let section_like = ["hotkeys", "hotkey", "keys", "keybinds", "keybindings", "controls", "input", "keyboard"].contains(&s.as_str());
    let name_like = n.contains("hotkey")
        || n.contains("keycode")
        || n.contains("scancode")
        || n.contains("keybind")
        || n.ends_with("key")
        || n.ends_with("keys")
        || n.ends_with("button")
        || n.ends_with("btn");
    if !name_like && !section_like {
        return false;
    }
    let v = value.trim().trim_matches('"').trim();
    let int_ok = keys::parse_int(v).is_some_and(|x| (-1..=i64::from(keys::PAD_LAST)).contains(&x));
    let name_ok = !v.is_empty() && v.len() <= 16 && keys::parse_name(v, None).is_some() && !v.chars().all(|c| c.is_ascii_digit());
    let combo_ok = v.contains('+') && v.split('+').all(|p| keys::parse_int(p).is_some());
    if name_like {
        int_ok || name_ok || combo_ok || v.is_empty()
    } else {
        // A key section: any key code, unless the name says it is a number of something.
        const NUMBERS: [&str; 18] = [
            "count", "size", "time", "delay", "scale", "speed", "max", "min", "limit", "level", "amount", "width",
            "height", "alpha", "duration", "interval", "threshold", "offset",
        ];
        section_like && !NUMBERS.iter().any(|x| n.contains(x)) && ((int_ok && !v.is_empty() && v != "0" && v != "-1") || name_ok)
    }
}

/// A copy that is not the value in use: `*.defaults.ini`, `*.factory.ini`, `…\Defaults\…`.
pub fn is_defaults_copy(rel: &str) -> bool {
    let l = rel.to_ascii_lowercase().replace('/', "\\");
    l.ends_with(".defaults.ini") || l.ends_with(".factory.ini") || l.contains("\\defaults\\") || l.ends_with(".default.ini")
}

/// A classic SkyUI MCM script: its code calls `AddKeyMapOption` / `AddKeyMapOptionST` (a key
/// option of a `SKI_ConfigBase` menu, kept in the save).
pub const SCRIPT_CLASSIC_KEYMAP: u8 = 1;
/// A script whose code calls `RegisterForKey`.
pub const SCRIPT_REGISTER_FOR_KEY: u8 = 2;

/// The key flags of a `.pex`: only **call sites** count — the body of a member function (one
/// with a `self`: an event, a menu callback) that calls `AddKeyMapOption(ST)` /
/// `RegisterForKey`. Not counted: a script that defines or declares them (SkyUI's
/// `SKI_ConfigBase`, SKSE's `Form` / `Input` / alias scripts), and a `Global` helper that calls
/// them on an object its caller passes (Kris Papyrus Extender's
/// `PyramidUtils.RegisterForAllAlphaNumericKeys(akForm)`): it binds a key only when a member
/// function of its own mod calls it ([`ModScriptKeys`]). A cheap byte search first
/// (case-insensitive), the parse only for scripts that name them; a script that does not parse
/// counts as nothing.
pub fn script_key_flags(data: &[u8]) -> u8 {
    script_key_facts(data).0
}

const MAX_SCRIPT: usize = 64 << 20;

/// [`script_key_flags`] and the script's `Global` functions that call `RegisterForKey`:
/// (script, function), lower case.
fn script_key_facts(data: &[u8]) -> (u8, Vec<(String, String)>) {
    if data.len() > MAX_SCRIPT {
        return (0, Vec::new());
    }
    let lower = data.to_ascii_lowercase();
    let has = |needle: &[u8]| memchr::memmem::find(&lower, needle).is_some();
    let (keymap, register) = (has(b"addkeymapoption"), has(b"registerforkey"));
    if !keymap && !register {
        return (0, Vec::new());
    }
    let Ok(info) = crate::pex::parse_code(data) else { return (0, Vec::new()) };
    let called = |names: &[&str]| names.iter().any(|n| info.member_calls(n)) && !names.iter().any(|n| info.defines(n));
    let mut f = 0u8;
    if keymap && called(&["AddKeyMapOption", "AddKeyMapOptionST"]) {
        f |= SCRIPT_CLASSIC_KEYMAP;
    }
    if register && called(&["RegisterForKey"]) {
        f |= SCRIPT_REGISTER_FOR_KEY;
    }
    let mut helpers = Vec::new();
    if register
        && !info.defines("RegisterForKey")
        && let Some(object) = info.objects.first()
    {
        for (from, to) in &info.global_calls {
            if to.eq_ignore_ascii_case("RegisterForKey") {
                helpers.push((object.to_ascii_lowercase(), from.to_ascii_lowercase()));
            }
        }
    }
    (f, helpers)
}

/// The key flags of one mod's scripts (the «невидимые» list): [`script_key_flags`] of each, and
/// `SCRIPT_REGISTER_FOR_KEY` for a script whose member function calls a `Global` helper of a
/// script of the **same** mod that calls `RegisterForKey` (a quest's `OnInit` →
/// `MyUtil.RegisterKeys(self)` → `akForm.RegisterForKey(…)`), resolved by script and function
/// name within the mod. A library's helper is called only from other mods, so the library stays
/// out (Kris Papyrus Extender's `PyramidUtils`).
///
/// Feed every script with [`ModScriptKeys::add`]; when [`ModScriptKeys::needs_callers`] says so
/// (the mod has such a helper — rare), feed them again with [`ModScriptKeys::add_caller`]: a
/// caller does not name `RegisterForKey`, so the first pass cannot tell it.
#[derive(Debug, Default)]
pub struct ModScriptKeys {
    flags: Vec<(String, u8)>,
    /// (script, `Global` function) calling `RegisterForKey`, lower case.
    helpers: Vec<(String, String)>,
}

impl ModScriptKeys {
    /// First pass: a script of the mod (`path` as the caller names it).
    pub fn add(&mut self, path: &str, data: &[u8]) {
        let (f, helpers) = script_key_facts(data);
        if f != 0 {
            self.flags.push((path.to_string(), f));
        }
        for h in helpers {
            if !self.helpers.contains(&h) {
                self.helpers.push(h);
            }
        }
    }

    /// The mod has a `Global` helper that calls `RegisterForKey`: its callers need a second pass.
    pub fn needs_callers(&self) -> bool {
        !self.helpers.is_empty()
    }

    /// Second pass: `path` counts when a member function of it calls one of the mod's helpers.
    pub fn add_caller(&mut self, path: &str, data: &[u8]) {
        if self.helpers.is_empty() || data.len() > MAX_SCRIPT {
            return;
        }
        let lower = data.to_ascii_lowercase();
        if !self.helpers.iter().any(|(_, f)| memchr::memmem::find(&lower, f.as_bytes()).is_some()) {
            return;
        }
        let Ok(info) = crate::pex::parse_code(data) else { return };
        let calls = info
            .member_static_calls
            .iter()
            .any(|(c, f)| self.helpers.iter().any(|(hc, hf)| c.eq_ignore_ascii_case(hc) && f.eq_ignore_ascii_case(hf)));
        if calls {
            self.flags.push((path.to_string(), SCRIPT_REGISTER_FOR_KEY));
        }
    }

    /// (path, flags), sorted, one entry per path.
    pub fn into_flags(self) -> Vec<(String, u8)> {
        let mut by: std::collections::BTreeMap<String, u8> = std::collections::BTreeMap::new();
        for (p, f) in self.flags {
            *by.entry(p).or_default() |= f;
        }
        by.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{ALT, CTRL, SHIFT};

    fn b(id: &str, owner: &str, chord: Chord, ctx: &[&str]) -> EBinding {
        EBinding {
            id: id.into(),
            owner: owner.into(),
            action: id.into(),
            game: false,
            chords: vec![chord],
            trigger: Trigger::Press,
            contexts: ctx.iter().map(|c| c.to_string()).collect(),
            active: true,
            inactive_reason: None,
            reliability: Reliability::Schema,
            event: None,
            held: None,
            follows: None,
        }
    }

    fn k(code: u32) -> Chord {
        Chord::key(code)
    }

    fn sev(c: &[Conflict], s: Severity) -> Vec<Vec<String>> {
        c.iter().filter(|x| x.severity == s).map(|x| x.bindings.clone()).collect()
    }

    #[test]
    fn contexts_overlap() {
        assert_eq!(context_overlap("global", "photo").as_deref(), Some("photo"));
        assert_eq!(context_overlap("unknown", "gameplay").as_deref(), Some("gameplay"));
        assert_eq!(context_overlap("menu", "inventory").as_deref(), Some("inventory"));
        assert_eq!(context_overlap("menu", "console"), None);
        assert_eq!(context_overlap("wheel", "gameplay"), None);
        assert_eq!(context_overlap("unknown", "unknown").as_deref(), Some("unknown"));
    }

    /// The five rules of §1.4 as fixtures: same key → modifiers → contexts → active → role.
    #[test]
    fn the_five_rules() {
        let mut v = vec![
            // F1: three mods in the world — red.
            b("risa", "Risa", k(0x3B), &["gameplay"]),
            b("smf", "SKSE Menu Framework", k(0x3B), &["global"]),
            b("skyui", "SkyUI", k(0x3B), &["gameplay"]),
            // `;` vs Shift+; — amber (modifiers), not red.
            b("semi", "A", k(0x27), &["gameplay"]),
            b("semi-shift", "B", Chord { code: 0x27, mods: SHIFT }, &["gameplay"]),
            // Ctrl+Shift+F12 vs F12 with another modifier set: nothing.
            b("crash", "Crash Logger", Chord { code: 0x58, mods: CTRL | SHIFT }, &["global"]),
            b("f12-alt", "C", Chord { code: 0x58, mods: ALT }, &["gameplay"]),
            // E in the wheel vs E in photo mode: no overlap.
            b("wheel-e", "Wheeler", k(0x12), &["wheel"]),
            b("photo-e", "PhotoMode", k(0x12), &["photo"]),
            // Lean keys switched off: info.
            b("lean", "FP Camera Settle", k(0x10), &["gameplay"]),
            b("q-mod", "D", k(0x10), &["gameplay"]),
            // A held modifier is not a press.
            b("btps", "BTPS", k(0x2A), &["gameplay"]),
            b("oii", "OII", k(0x2A), &["gameplay"]),
            // One mod, one action, two settings: nothing; one mod, two actions: red.
            b("dmenu", "dMenu", k(201), &["gameplay"]),
            b("w-a", "Wheeler", k(0x22), &["gameplay"]),
            b("w-b", "Wheeler", k(0x22), &["gameplay"]),
            // A guess: amber.
            b("guess", "E", k(0x3C), &["gameplay"]),
            b("nmlff", "NMLFF", k(0x3C), &["gameplay"]),
            // One mod's plain key and its Shift variant: designed, nothing.
            b("cs-plain", "Clutter", k(0x4F), &["gameplay"]),
            b("cs-shift", "Clutter", Chord { code: 0x4F, mods: SHIFT }, &["gameplay"]),
        ];
        v[9].active = false;
        v[9].inactive_reason = Some("[Lean] bManualEnabled = false".into());
        v[11].trigger = Trigger::Modifier;
        v[12].trigger = Trigger::Modifier;
        v[16].reliability = Reliability::Possible;
        v[13].chords.push(k(201));
        let c = resolve(&v);
        assert_eq!(sev(&c, Severity::Conflict), vec![vec!["w-a".to_string(), "w-b".into()], vec!["risa".into(), "skyui".into(), "smf".into()]]);
        let red_f1 = c.iter().find(|x| x.severity == Severity::Conflict && x.chord == k(0x3B)).unwrap();
        assert!(red_f1.text.starts_with("Конфликт: F1 в мире назначена сразу 3 модам"), "{}", red_f1.text);
        assert_eq!(red_f1.contexts, vec!["gameplay".to_string()]);
        assert_eq!(red_f1.id, conflict_id(k(0x3B), &red_f1.bindings));
        let self_red = c.iter().find(|x| x.chord == k(0x22)).unwrap();
        assert!(self_red.text.contains("у мода «Wheeler» назначена сразу 2 действиям"), "{}", self_red.text);
        let amber = sev(&c, Severity::Overlap);
        assert!(amber.contains(&vec!["semi".to_string(), "semi-shift".into()]));
        assert!(amber.contains(&vec!["guess".to_string(), "nmlff".into()]));
        assert_eq!(amber.len(), 2, "{amber:?}");
        let mods = c.iter().find(|x| x.reason == Reason::Modifiers).unwrap();
        assert_eq!(mods.chord, Chord { code: 0x27, mods: SHIFT });
        assert_eq!(sev(&c, Severity::Info), vec![vec!["lean".to_string(), "q-mod".into()]]);
        assert!(c.iter().find(|x| x.severity == Severity::Info).unwrap().text.contains("bManualEnabled"));
    }

    #[test]
    fn game_overlaps_and_global() {
        let mut game = b("g|gameplay|Sprint", "Игра", k(0x38), &["gameplay"]);
        game.game = true;
        game.event = Some("Sprint".into());
        let mut game2 = b("g|gameplay|Hotkey1", "Игра", k(0x4F), &["gameplay"]);
        game2.game = true;
        game2.chords.push(k(0x02));
        let mut game_menu = b("g|menu|Accept", "Игра", k(0x38), &["menu"]);
        game_menu.game = true;
        let v = vec![
            game,
            game2,
            game_menu,
            b("dodge", "TK Dodge", k(0x38), &["gameplay"]),
            b("clutter", "Clutter Settler", k(0x4F), &["gameplay"]),
            b("console", "Console++", k(0x38), &["console"]),
            b("unk", "X", k(0x02), &["unknown"]),
        ];
        let c = resolve(&v);
        assert!(c.iter().all(|x| x.severity == Severity::Overlap && x.reason == Reason::Game), "{c:#?}");
        assert_eq!(c.len(), 3);
        let sprint = c.iter().find(|x| x.chord == k(0x38)).unwrap();
        assert_eq!(sprint.bindings, vec!["dodge".to_string(), "g|gameplay|Sprint".into()]);
        assert!(sprint.text.contains("«Рывок» (Sprint)"), "{}", sprint.text);
        // The game against itself never: Accept (menu) vs Sprint (gameplay) differ anyway.
        assert!(!c.iter().any(|x| x.bindings.iter().all(|id| id.starts_with("g|"))));
    }

    /// A mod's plain key against the game's same key with a modifier (and the other way round)
    /// is amber like between two mods (review finding 6); the game against itself and a mod
    /// against its own variant stay quiet.
    #[test]
    fn game_keys_with_modifiers_overlap() {
        let game = |id: &str, event: &str, chord: Chord| {
            let mut g = b(id, "Игра", chord, &["gameplay"]);
            g.game = true;
            g.event = Some(event.into());
            g
        };
        let v = vec![
            game("g|shot", "Multi-Screenshot", Chord { code: 0xB7, mods: CTRL }),
            game("g|shot1", "Screenshot", k(0xB7)),
            b("prtsc", "Snap", k(0xB7), &["gameplay"]),
            game("g|hk1", "Hotkey1", k(0x4F)),
            b("cs-shift", "Clutter", Chord { code: 0x4F, mods: SHIFT }, &["gameplay"]),
        ];
        let c = resolve(&v);
        // PrtSc: the exact overlap with Screenshot, and the plain mod key on Ctrl+PrtSc.
        let plain = c.iter().find(|x| x.chord == Chord { code: 0xB7, mods: CTRL }).expect("mod PrtSc vs game Ctrl+PrtSc");
        assert_eq!((plain.severity, plain.reason), (Severity::Overlap, Reason::Modifiers));
        assert_eq!(plain.bindings, vec!["g|shot".to_string(), "prtsc".into()]);
        assert!(plain.text.contains("PrintScreen без модификатора у «prtsc» (Snap) сработает и при Ctrl+PrintScreen у «g|shot» (Игра)"), "{}", plain.text);
        assert!(c.iter().any(|x| x.chord == k(0xB7) && x.reason == Reason::Game));
        // The game's plain Num1 on the mod's Shift+Num1.
        let num = c.iter().find(|x| x.chord == Chord { code: 0x4F, mods: SHIFT }).expect("game Num1 vs mod Shift+Num1");
        assert_eq!(num.bindings, vec!["cs-shift".to_string(), "g|hk1".into()]);
        assert!(num.text.contains("игра срабатывает на свои клавиши и при зажатых Shift / Ctrl / Alt"), "{}", num.text);
        // Never the game against itself (Screenshot vs Multi-Screenshot).
        assert!(!c.iter().any(|x| x.bindings.iter().all(|id| id.starts_with("g|"))));
        assert_eq!(c.len(), 3, "{c:#?}");
    }

    /// Two mods with `F1` and `Shift+F1` each: red on both chords; the amber «plain F1 on
    /// Shift+F1» of the same two bindings is not shown again (review finding 7). A third mod with
    /// plain F1 only is red with both on F1: its amber on Shift+F1 is hidden too.
    #[test]
    fn amber_inside_a_red_group_is_hidden() {
        let mut a = b("a", "A", k(0x3B), &["gameplay"]);
        a.chords.push(Chord { code: 0x3B, mods: SHIFT });
        let mut bb = b("b", "B", k(0x3B), &["gameplay"]);
        bb.chords.push(Chord { code: 0x3B, mods: SHIFT });
        let c = resolve(&[a.clone(), bb.clone()]);
        assert_eq!(sev(&c, Severity::Conflict).len(), 2, "{c:#?}");
        assert!(sev(&c, Severity::Overlap).is_empty(), "{c:#?}");
        let c = resolve(&[a, bb, b("c", "C", k(0x3B), &["gameplay"])]);
        assert!(sev(&c, Severity::Overlap).is_empty(), "{c:#?}");
        assert_eq!(sev(&c, Severity::Conflict), vec![vec!["a".to_string(), "b".into(), "c".into()], vec!["a".to_string(), "b".into()]]);
    }

    /// The same as four separate bindings (second review, finding 1): red F1 {a1, b1} and
    /// Shift+F1 {a2, b2}; the ambers {a1, b2} and {b1, a2} fit in no single red group, yet each of
    /// their bindings is red on that key with the same two mods — hidden. An amber stays when one
    /// of its bindings is in no red group, or when its mods never meet in one red group.
    #[test]
    fn amber_across_red_groups_is_hidden() {
        let shift = Chord { code: 0x3B, mods: SHIFT };
        let four = vec![
            b("a1", "A", k(0x3B), &["gameplay"]),
            b("a2", "A", shift, &["gameplay"]),
            b("b1", "B", k(0x3B), &["gameplay"]),
            b("b2", "B", shift, &["gameplay"]),
        ];
        let c = resolve(&four);
        assert_eq!(sev(&c, Severity::Conflict), vec![vec!["a1".to_string(), "b1".into()], vec!["a2".to_string(), "b2".into()]], "{c:#?}");
        assert!(sev(&c, Severity::Overlap).is_empty(), "{c:#?}");
        // Without a2: b2 is in no red group — the amber {a1, b2} on Shift+F1 stays (A's plain F1
        // fires on B's Shift+F1, which no red group shows).
        let three: Vec<EBinding> = four.iter().filter(|x| x.id != "a2").cloned().collect();
        let c = resolve(&three);
        assert_eq!(sev(&c, Severity::Conflict), vec![vec!["a1".to_string(), "b1".into()]]);
        assert_eq!(sev(&c, Severity::Overlap), vec![vec!["a1".to_string(), "b2".into()]], "{c:#?}");
        // Four mods, one binding each: red F1 {A, B} and Shift+F1 {C, D}; every binding is red,
        // but A and C never meet in a red group — the amber stays.
        let apart = vec![
            b("a", "A", k(0x3B), &["gameplay"]),
            b("b", "B", k(0x3B), &["gameplay"]),
            b("c", "C", shift, &["gameplay"]),
            b("d", "D", shift, &["gameplay"]),
        ];
        let c = resolve(&apart);
        assert_eq!(sev(&c, Severity::Conflict).len(), 2, "{c:#?}");
        let amber: Vec<&Conflict> = c.iter().filter(|x| x.severity == Severity::Overlap).collect();
        assert_eq!(amber.len(), 1, "{c:#?}");
        assert_eq!((amber[0].chord, amber[0].bindings.clone()), (shift, vec!["a".to_string(), "b".into(), "c".into(), "d".into()]));
    }

    #[test]
    fn free_keys_with_and_without_tkl() {
        let v = vec![b("a", "A", k(0x3B), &["gameplay"]), b("b", "B", k(0x3C), &["gameplay"]), b("n", "N", k(0x3D), &["photo"])];
        let f = free_keys(&v, "a", Some(k(0x3B)), &["gameplay".to_string()], Device::Keyboard, false, 3);
        assert_eq!(f, vec![k(0x3D), k(0x3E), k(0x3F)], "F3 is taken only in photo mode");
        let f = free_keys(&v, "a", Some(k(0x4F)), &["gameplay".to_string()], Device::Keyboard, true, 50);
        assert!(f.iter().all(|c| !keys::is_numpad(c.code)), "TKL: never the numpad");
        let f = free_keys(&v, "a", Some(k(0x4F)), &["gameplay".to_string()], Device::Keyboard, false, 2);
        assert!(f.iter().all(|c| keys::is_numpad(c.code)), "same block first: {f:?}");
        let f = free_keys(&v, "a", None, &["gameplay".to_string()], Device::Mouse, false, 10);
        assert_eq!(f.first(), Some(&k(258)));
        assert!(f.iter().all(|c| (258..=263).contains(&c.code)));
    }

    #[test]
    fn the_possible_key_rule() {
        assert!(looks_like_key("Hotkeys", "PauseKey", "60"));
        assert!(looks_like_key("General", "iToggleKey", "38"));
        assert!(looks_like_key("Main", "ToggleKey", "0xD2"));
        assert!(looks_like_key("Keys", "OpenMenu", "211"));
        assert!(looks_like_key("Main", "Hotkey", "F1"));
        assert!(looks_like_key("Main", "ToggleKeys", "0x2A+0x2F"));
        assert!(!looks_like_key("Main", "bToggleKey", "1"), "Hungarian bool");
        assert!(!looks_like_key("Main", "fKeyDelay", "0.5"));
        assert!(!looks_like_key("Main", "VirtualKeyArrowScale", "1.5"));
        assert!(!looks_like_key("Main", "sKeyword", "abc"));
        assert!(!looks_like_key("Main", "Count", "5"));
        assert!(!looks_like_key("Keys", "Count", "0"));
        assert!(!looks_like_key("Hotkeys", "Count", "5"));
        assert!(!looks_like_key("Controls", "fHoldDelay", "5"));
        assert!(!looks_like_key("Main", "TranslationKey", "Hello world"));
        assert!(is_defaults_copy(r"SKSE\Plugins\Risa\Defaults\Risa.ini"));
        assert!(is_defaults_copy(r"SKSE\Plugins\x.defaults.ini"));
        assert!(!is_defaults_copy(r"SKSE\Plugins\x.ini"));
    }

    /// Only call sites count (review finding 3): a menu that calls `AddKeyMapOptionST`, a quest
    /// that calls `RegisterForKey`; never the scripts that define or declare them (SkyUI's
    /// `SKI_ConfigBase`, SKSE's `Form` / `Input`, an extender re-declaring the native), nor
    /// bytes that only mention the names.
    #[test]
    fn script_flags() {
        use crate::pex::{MEMBER_NATIVE, PLAIN, write_minimal, write_with_calls};
        let menu = write_with_calls("MyConfig", "SKI_ConfigBase", &[("OnPageReset", PLAIN, &["AddKeyMapOptionST"][..])], 1);
        assert_eq!(script_key_flags(&menu), SCRIPT_CLASSIC_KEYMAP);
        let both = write_with_calls(
            "MyConfig",
            "SKI_ConfigBase",
            &[("OnPageReset", PLAIN, &["addkeymapoption"][..]), ("OnInit", PLAIN, &["RegisterForKey"][..])],
            1,
        );
        assert_eq!(script_key_flags(&both), SCRIPT_CLASSIC_KEYMAP | SCRIPT_REGISTER_FOR_KEY);
        let quest = write_with_calls("KeyWatcher", "Quest", &[("OnInit", PLAIN, &["RegisterForKey"][..]), ("OnKeyDown", PLAIN, &[][..])], 1);
        assert_eq!(script_key_flags(&quest), SCRIPT_REGISTER_FOR_KEY);
        // Declarations only.
        let form = write_minimal("Form", "", &[("RegisterForKey", MEMBER_NATIVE), ("UnregisterForKey", MEMBER_NATIVE)], 1);
        assert_eq!(script_key_flags(&form), 0, "SKSE's Form.pex declares the native");
        let base = write_with_calls(
            "SKI_ConfigBase",
            "Quest",
            &[("AddKeyMapOption", PLAIN, &[][..]), ("AddKeyMapOptionST", PLAIN, &["AddKeyMapOption"][..])],
            1,
        );
        assert_eq!(script_key_flags(&base), 0, "the library defines it (and calls it itself)");
        let defined_only = write_minimal("Plain", "SKI_ConfigBase", &[("AddKeyMapOptionST", PLAIN), ("RegisterForKey", PLAIN)], 1);
        assert_eq!(script_key_flags(&defined_only), 0);
        // A library's Global helper registering the form its caller passes (KPE's PyramidUtils).
        let helper = write_with_calls("PyramidUtils", "", &[("RegisterForAllAlphaNumericKeys", 0x01, &["RegisterForKey"][..])], 1);
        assert_eq!(script_key_flags(&helper), 0, "a Global helper binds no key itself");
        // A compiler that writes another object size field still counts (QuickLoot IE).
        let mut odd = menu.clone();
        let at = (0..odd.len().saturating_sub(4))
            .rev()
            .find(|&p| u32::from_be_bytes([odd[p], odd[p + 1], odd[p + 2], odd[p + 3]]) as usize + p == odd.len())
            .expect("the size field");
        odd[at..at + 4].copy_from_slice(&0xA66A_0000u32.to_be_bytes());
        assert_eq!(script_key_flags(&odd), SCRIPT_CLASSIC_KEYMAP);
        // Names in bytes that are no script; an empty file.
        assert_eq!(script_key_flags(b"..SKI_ConfigBase..AddKeyMapOptionST..RegisterForKey"), 0);
        assert_eq!(script_key_flags(b""), 0);
    }

    /// Feeds a mod's scripts through both passes, as the preflight scan does.
    fn mod_flags(scripts: &[(&str, Vec<u8>)]) -> Vec<(String, u8)> {
        let mut m = ModScriptKeys::default();
        for (p, d) in scripts {
            m.add(p, d);
        }
        if m.needs_callers() {
            for (p, d) in scripts {
                m.add_caller(p, d);
            }
        }
        m.into_flags()
    }

    /// Second review, finding 2: a member function calling a Global helper of its own mod that
    /// calls `RegisterForKey` counts (the caller's script); a library's helper called only by
    /// another mod counts for neither; a same-named function of another class is no call.
    #[test]
    fn own_global_helpers_count() {
        use crate::pex::{PLAIN, write_with_calls};
        let util = write_with_calls("MyUtil", "", &[("RegisterKeys", 0x01, &["RegisterForKey"][..]), ("Other", 0x01, &[][..])], 1);
        let quest = write_with_calls("MyQuest", "Quest", &[("OnInit", PLAIN, &["MyUtil.RegisterKeys"][..]), ("OnKeyDown", PLAIN, &[][..])], 1);
        let other = write_with_calls("OtherQuest", "Quest", &[("OnInit", PLAIN, &["OtherUtil.RegisterKeys", "MyUtil.Other"][..])], 1);
        // A Global caller of the helper is no member call either.
        let global_caller = write_with_calls("MyLib", "", &[("Setup", 0x01, &["MyUtil.RegisterKeys"][..])], 1);
        let flags = mod_flags(&[
            ("scripts/MyUtil.pex", util.clone()),
            ("scripts/MyQuest.pex", quest.clone()),
            ("scripts/OtherQuest.pex", other),
            ("scripts/MyLib.pex", global_caller),
        ]);
        assert_eq!(flags, vec![("scripts/MyQuest.pex".to_string(), SCRIPT_REGISTER_FOR_KEY)]);
        // The helper and its caller in one script (its own class named by the compiler).
        let both = write_with_calls("Both", "Quest", &[("Bind", 0x01, &["RegisterForKey"][..]), ("OnInit", PLAIN, &["Both.Bind"][..])], 1);
        assert_eq!(mod_flags(&[("scripts/Both.pex", both)]), vec![("scripts/Both.pex".to_string(), SCRIPT_REGISTER_FOR_KEY)]);
        // A direct caller keeps its flags and gets no duplicate entry.
        let direct = write_with_calls("Direct", "Quest", &[("OnInit", PLAIN, &["RegisterForKey", "MyUtil.RegisterKeys"][..])], 1);
        let flags = mod_flags(&[("scripts/MyUtil.pex", util.clone()), ("scripts/Direct.pex", direct)]);
        assert_eq!(flags, vec![("scripts/Direct.pex".to_string(), SCRIPT_REGISTER_FOR_KEY)]);
        // A library (Kris Papyrus Extender): its helper, no caller of its own — nothing; the mod
        // that calls it does not have the helper — nothing either (resolved within a mod only).
        let pyramid = write_with_calls("PyramidUtils", "", &[("RegisterForAllAlphaNumericKeys", 0x01, &["RegisterForKey"][..])], 1);
        let lib_member = write_with_calls("PyramidQuest", "Quest", &[("OnInit", PLAIN, &["PyramidUtils.GetVersion"][..])], 1);
        assert!(mod_flags(&[("scripts/PyramidUtils.pex", pyramid), ("scripts/PyramidQuest.pex", lib_member)]).is_empty());
        let user = write_with_calls("UserQuest", "Quest", &[("OnInit", PLAIN, &["PyramidUtils.RegisterForAllAlphaNumericKeys"][..])], 1);
        assert!(mod_flags(&[("scripts/UserQuest.pex", user)]).is_empty());
        // Without the second pass the caller is not known (it does not name RegisterForKey).
        let mut m = ModScriptKeys::default();
        m.add("scripts/MyQuest.pex", &quest);
        assert!(!m.needs_callers() && m.into_flags().is_empty());
    }
}
