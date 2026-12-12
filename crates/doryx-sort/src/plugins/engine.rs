//! The two styles: constraint collection, the minimal reorder and explanations.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use doryx_core::text::fold_case;
use libloot::Plugin;
use plugins_rayon::prelude::*;

use super::items::Items;
use super::loot::{Evaluated, Session};
use super::masterlist;
use super::rules::{Rules, reason_after, reason_boundary, reason_master, reason_req};
use super::view::Func;
use super::{KIND, PluginsContext, selected_for, warning};
use crate::order;
use crate::{Confidence, Constraint, EngineOutput, Severity, SortMove, SortWarning, WarningKind};

fn no_masterlist(place_new: bool) -> SortWarning {
    warning(
        WarningKind::Masterlist,
        if place_new { Severity::Info } else { Severity::Warning },
        "Список LOOT не скачан: проверены только мастера, порядок мастер-файлов, генераторы и ваши \
         правила. Обновите masterlist, чтобы учесть правила LOOT"
            .to_owned(),
        Vec::new(),
    )
}

/// "Fix" style, or `place_new` when `new_plugins` is given.
pub(crate) fn fix(
    ctx: &PluginsContext,
    new_plugins: Option<&[String]>,
    progress: &dyn Fn(f32, &str),
) -> Result<EngineOutput, String> {
    progress(0.0, "Чтение списка плагинов");
    let items = Items::new(ctx.plugins);
    let focus: Option<Vec<bool>> = new_plugins.map(|names| {
        let mut f = vec![false; items.len()];
        for n in names {
            if let Some(i) = items.find(n) {
                f[i] = true;
            }
        }
        f
    });
    let mut locked = items.locked.clone();
    if let Some(f) = &focus {
        if !f.iter().any(|&x| x) {
            return Ok(EngineOutput::default());
        }
        for (l, &new) in locked.iter_mut().zip(f) {
            *l |= !new;
        }
    }

    let mut rules = Rules::new(&items, focus.as_deref());
    rules.masters(ctx.plugins);
    rules.master_boundary();
    rules.generated();
    rules.new_above_generated(ctx.plugins);
    rules.user_rules(ctx.rules);

    let mut extra = Vec::new();
    if masterlist::info(ctx.loot_dir).present {
        match loot_rules(ctx, &items, focus.as_deref(), &mut rules, progress) {
            Ok(ws) => extra = ws,
            Err(e) => extra.push(warning(
                WarningKind::Loot,
                Severity::Error,
                format!("LOOT не запустился ({e}). Проверены только мастера, генераторы и ваши правила"),
                Vec::new(),
            )),
        }
    } else {
        extra.push(no_masterlist(focus.is_some()));
    }
    progress(0.9, "Подбор минимальных перемещений");
    let mut warnings = extra;
    warnings.append(&mut rules.warnings);
    Ok(solve(&items, &locked, rules.constraints, warnings, focus.as_deref()))
}

/// (b) LOOT `after`/`req` metadata whose conditions hold.
fn loot_rules(
    ctx: &PluginsContext,
    items: &Items,
    focus: Option<&[bool]>,
    rules: &mut Rules,
    progress: &dyn Fn(f32, &str),
) -> Result<Vec<SortWarning>, String> {
    let mut s = Session::open(ctx, items, &|t| progress(0.1, t))?;
    if !s.masterlist {
        return Ok(std::mem::take(&mut s.warnings));
    }
    progress(0.25, "Чтение правил LOOT");
    let rels = s.relations(items, focus);
    let mut conds: Vec<String> = rels
        .iter()
        .flat_map(|r| r.condition.iter().chain(&r.constraint))
        .cloned()
        .collect();
    conds.sort_unstable();
    conds.dedup();
    progress(0.3, "Подготовка файлов для условий LOOT");
    let refs = s.prepare_view(ctx, &conds, &HashSet::new())?;
    // version("x.esp") reads the version LOOT parsed from the plugin's description.
    let mut version_of: Vec<usize> = refs
        .iter()
        .filter(|r| r.func == Func::Version)
        .filter_map(|r| items.find(&r.path))
        .collect();
    version_of.sort_unstable();
    version_of.dedup();
    if !version_of.is_empty() {
        s.load(ctx, &version_of, false, &|_, _| {});
    }
    progress(0.6, "Проверка условий LOOT");
    for r in &rels {
        let name = items.names[r.plugin].clone();
        let holds = r.condition.as_deref().is_none_or(|c| s.evaluate(c, &name))
            && r.constraint.as_deref().is_none_or(|c| s.evaluate(c, &name));
        if !holds {
            continue;
        }
        match r.other {
            Some(o) if items.active[o] => rules.loot_relation(r.plugin, o, r.req, r.user),
            Some(_) if r.req => rules.missing_requirement(r.plugin, &r.other_name, true),
            None if r.req => rules.missing_requirement(r.plugin, &r.other_name, false),
            _ => {}
        }
    }
    Ok(std::mem::take(&mut s.warnings))
}

/// Runs the minimal reorder with locked plugins as walls, re-checks the master/regular
/// boundary and builds the output. `focus` = `place_new`'s new plugins.
///
/// Walls: only constraints between two free plugins of the same segment take part. A
/// constraint that crosses a wall or touches a locked plugin keeps holding when it already
/// holds (nothing crosses a wall); otherwise it is dropped with a `Locked` warning, or, for a
/// new plugin, replaced by "as close as allowed": the edge of its own segment.
pub(crate) fn solve(
    items: &Items,
    locked: &[bool],
    cs: Vec<Constraint>,
    mut warnings: Vec<SortWarning>,
    focus: Option<&[bool]>,
) -> EngineOutput {
    let n = items.len();
    let mut kept: Vec<Constraint> = Vec::with_capacity(cs.len());
    for c in cs {
        if c.above == c.below || items.same_segment(c.above, c.below) {
            kept.push(c);
        } else if c.above > c.below {
            match focus.and_then(|f| nearest_allowed(items, f, &c)) {
                Some((near, w)) => {
                    warnings.push(w);
                    kept.extend(near);
                }
                None => warnings.push(wall_warning(items, &c)),
            }
        }
    }
    let mut cs = kept;
    let mut r = order::reorder(n, locked, &cs);
    for _ in 0..3 {
        let mut extra = boundary_pairs(items, locked, &r.order);
        // Defence in depth: whatever order.rs does, no free plugin may leave its segment.
        extra.extend(escaped(items, &r.order));
        if extra.is_empty() {
            break;
        }
        cs.extend(extra);
        r = order::reorder(n, locked, &cs);
    }
    let mut moves = order::to_moves(KIND, &items.names, &r, &cs);
    for m in &mut moves {
        let own = m.name.clone();
        m.related.retain(|x| *x != own);
    }
    warnings.extend(order::warnings(&items.names, &r, &cs));
    let mut seen = HashSet::new();
    warnings.retain(|w| seen.insert(w.text.clone()));
    EngineOutput { moves, warnings, rules_used: cs.len() }
}

/// `Locked` warning for a violated constraint that would need a plugin to cross a wall.
fn wall_warning(items: &Items, c: &Constraint) -> SortWarning {
    let (a, b) = (&items.names[c.above], &items.names[c.below]);
    let rule = format!("правило «{a}» выше «{b}» не применено: {}", c.reason);
    let (text, wall) = if let Some(w) = [c.below, c.above].into_iter().find(|&i| items.locked[i]) {
        let text = match items.pin[w] {
            Some(idx) => format!("Плагин «{}» закреплён на позиции {idx} (lockedorder.txt) — {rule}", items.names[w]),
            None => format!("«{}» — основной файл игры и не двигается — {rule}", items.names[w]),
        };
        (text, w)
    } else {
        let w = items.wall_between(c.above, c.below).unwrap_or(c.above);
        let text = format!(
            "Между «{a}» и «{b}» стоит {}, через него плагины не переставляются — {rule}",
            items.wall_label(w)
        );
        (text, w)
    };
    let mut names = vec![a.clone(), b.clone()];
    if !names.contains(&items.names[wall]) {
        names.push(items.names[wall].clone());
    }
    warning(WarningKind::Locked, Severity::Info, text, names)
}

/// `place_new`: a new plugin that should cross a wall goes to the edge of its own segment
/// (as close as allowed) instead, with a warning. `None` inside: already at the edge.
fn nearest_allowed(
    items: &Items,
    focus: &[bool],
    c: &Constraint,
) -> Option<(Option<Constraint>, SortWarning)> {
    // `c.above` sits below `c.below`: either `c.above` goes up or `c.below` goes down.
    let (new, up) = if focus[c.above] && !items.locked[c.above] {
        (c.above, true)
    } else if focus[c.below] && !items.locked[c.below] {
        (c.below, false)
    } else {
        return None;
    };
    let other = if up { c.below } else { c.above };
    let (first, last) = items.segment_bounds(new);
    let (wall, edge) = if up {
        (items.prev_wall[new]?, (new != first).then_some((new, first)))
    } else {
        (items.next_wall[new]?, (new != last).then_some((last, new)))
    };
    let (n, o) = (&items.names[new], &items.names[other]);
    let text = if up {
        format!(
            "Новый плагин «{n}» должен грузиться раньше «{o}», но между ними {} — он поставлен как можно выше, сразу после него ({})",
            items.wall_label(wall),
            c.reason
        )
    } else {
        format!(
            "Новый плагин «{n}» должен грузиться после «{o}», но между ними {} — он поставлен как можно ниже, перед ним ({})",
            items.wall_label(wall),
            c.reason
        )
    };
    let w = warning(
        WarningKind::Locked,
        Severity::Warning,
        text.clone(),
        vec![n.clone(), o.clone(), items.names[wall].clone()],
    );
    let near = edge.map(|(above, below)| Constraint {
        above,
        below,
        confidence: c.confidence,
        reason: text,
        related: vec![o.clone(), items.names[wall].clone()],
        rule_id: c.rule_id.clone(),
    });
    Some((near, w))
}

/// Active (master, regular) pairs in one segment where the master ends up below the regular
/// plugin (masters across a wall cannot be fixed by moving).
fn boundary_pairs(items: &Items, locked: &[bool], order: &[usize]) -> Vec<Constraint> {
    let mut regular: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for &i in order.iter().filter(|&&i| items.active[i] && !items.locked[i]) {
        if items.master[i] {
            let fixable = |g: usize| items.same_segment(i, g) && !(locked[g] && locked[i]);
            out.extend(regular.iter().filter(|&&g| fixable(g)).map(|&g| Constraint {
                above: i,
                below: g,
                confidence: Confidence::High,
                reason: reason_boundary(&items.names[i], &items.names[g]),
                related: vec![items.names[i].clone(), items.names[g].clone()],
                rule_id: None,
            }));
        } else {
            regular.push(i);
        }
        if out.len() > 50_000 {
            break;
        }
    }
    out
}

/// Free plugins whose nearest wall above changed in `order`: pin them to their segment.
fn escaped(items: &Items, order: &[usize]) -> Vec<Constraint> {
    let mut out = Vec::new();
    let mut last_wall = None;
    for &i in order {
        if items.locked[i] {
            last_wall = Some(i);
            continue;
        }
        if last_wall == items.prev_wall[i] {
            continue;
        }
        let names = &items.names;
        let pin = |above: usize, below: usize, w: usize| Constraint {
            above,
            below,
            confidence: Confidence::High,
            reason: format!("«{}» не переходит через {}", names[i], items.wall_label(w)),
            related: vec![names[w].clone()],
            rule_id: None,
        };
        if let Some(w) = items.prev_wall[i] {
            out.push(pin(w, i, w));
        }
        if let Some(w) = items.next_wall[i] {
            out.push(pin(i, w, w));
        }
    }
    out
}

/// "LOOT" style: the full libloot order with the fewest moves, every move explained.
pub(crate) fn loot(ctx: &PluginsContext, progress: &dyn Fn(f32, &str)) -> Result<EngineOutput, String> {
    progress(0.0, "Подготовка LOOT");
    let items = Items::new(ctx.plugins);
    let mut warnings = Vec::new();
    if !masterlist::info(ctx.loot_dir).present {
        warnings.push(no_masterlist(false));
    }
    let mut s = Session::open(ctx, &items, &|t| progress(0.01, t))?;
    s.add_user_rules(&items, ctx.rules);
    let active = items.active_indices();

    progress(0.03, "Проверка условий LOOT");
    let conds = s.all_conditions(&items, &active);
    let crc: HashSet<String> = active
        .iter()
        .filter(|&&i| ctx.plugins.plugins[i].header_error.is_none())
        .map(|&i| fold_case(&items.names[i]).into_owned())
        .collect();
    let refs = s.prepare_view(ctx, &conds, &crc)?;
    let mut inactive_versions: Vec<usize> = refs
        .iter()
        .filter(|r| r.func == Func::Version)
        .filter_map(|r| items.find(&r.path))
        .filter(|&i| !items.active[i])
        .collect();
    inactive_versions.sort_unstable();
    inactive_versions.dedup();
    if !inactive_versions.is_empty() {
        s.load(ctx, &inactive_versions, false, &|_, _| {});
    }

    let report = |done: usize, total: usize| {
        let f = done as f32 / total.max(1) as f32;
        progress(0.08 + 0.52 * f, &format!("Загрузка плагинов для LOOT: {done} из {total}"));
    };
    s.load(ctx, &active, true, &report);

    progress(0.6, "Сортировка LOOT — на большой сборке до минуты");
    let names: Vec<&str> = active
        .iter()
        .filter(|&&i| s.loaded_full().contains(fold_case(&items.names[i]).as_ref()))
        .map(|&i| items.names[i].as_str())
        .collect();
    let sorted = match s.sort(&names) {
        Ok(v) => v,
        Err(e) => {
            let mut ws = std::mem::take(&mut s.warnings);
            drop(s);
            ws.push(warning(
                WarningKind::Loot,
                Severity::Error,
                format!(
                    "LOOT не смог отсортировать плагины: {e}. Показаны только исправления реальных проблем"
                ),
                Vec::new(),
            ));
            let mut out = fix(ctx, None, &|f, t| progress(0.7 + 0.3 * f, t))?;
            ws.append(&mut warnings);
            ws.append(&mut out.warnings);
            out.warnings = ws;
            return Ok(out);
        }
    };

    progress(0.75, "Подбор минимальных перемещений");
    let sorted_idx: Vec<usize> = sorted.iter().filter_map(|n| items.find(n)).collect();
    // LOOT's order within each segment between locked plugins (nothing crosses those): a
    // chain of consecutive pairs per segment.
    let mut last_in_seg: HashMap<u32, usize> = HashMap::new();
    let mut cs: Vec<Constraint> = Vec::new();
    for &i in sorted_idx.iter().filter(|&&i| !items.locked[i]) {
        if let Some(prev) = last_in_seg.insert(items.seg[i], i) {
            cs.push(Constraint {
                above: prev,
                below: i,
                confidence: Confidence::Low,
                reason: "Порядок LOOT".to_owned(),
                related: vec![items.names[prev].clone(), items.names[i].clone()],
                rule_id: None,
            });
        }
    }
    let mut masters = Rules::new(&items, None);
    masters.masters(ctx.plugins);
    cs.append(&mut masters.constraints);
    warnings.append(&mut masters.warnings);
    if let Some(w) = locked_differ(&items, &sorted_idx) {
        warnings.push(w);
    }
    let mut out = solve(&items, &items.locked, cs, warnings, None);

    progress(0.85, "Объяснение перемещений");
    explain(&s, ctx, &items, &active, &mut out.moves);
    let mut ws = std::mem::take(&mut s.warnings);
    ws.append(&mut out.warnings);
    out.warnings = ws;
    Ok(out)
}

/// One Info warning when LOOT would place locked plugins elsewhere (they never move).
fn locked_differ(items: &Items, sorted: &[usize]) -> Option<SortWarning> {
    let free_rank = |seq: &mut dyn Iterator<Item = usize>| -> HashMap<usize, usize> {
        // For each locked item: number of free active items above it.
        let mut above = 0;
        let mut out = HashMap::new();
        for i in seq {
            if items.locked[i] {
                out.insert(i, above);
            } else {
                above += 1;
            }
        }
        out
    };
    let cur = free_rank(&mut items.active_indices().into_iter());
    let new = free_rank(&mut sorted.iter().copied());
    let names: Vec<String> = cur
        .iter()
        .filter(|(i, n)| new.get(i).is_some_and(|m| m != *n) && items.pin[**i].is_some())
        .map(|(i, _)| items.names[*i].clone())
        .collect();
    (!names.is_empty()).then(|| {
        warning(
            WarningKind::Locked,
            Severity::Info,
            format!(
                "Закреплённые плагины не двигаются: LOOT поставил бы иначе {} из них",
                names.len()
            ),
            names,
        )
    })
}

/// Rewrites the reason of every LOOT move with the strongest relation it fixes: masters and
/// requirements (High), userlist rules (High), masterlist `after` and groups (Medium), record
/// overlap (Low), else «Порядок LOOT» (Low).
fn explain(s: &Session, ctx: &PluginsContext, items: &Items, active: &[usize], moves: &mut [SortMove]) {
    if moves.is_empty() {
        return;
    }
    let n = items.len();
    // New positions: apply the moves to the current list.
    let mut new_pos: Vec<usize> = (0..n).collect();
    if let Ok(applied) = order::apply_moves(&items.names, moves) {
        for (k, name) in applied.order.iter().enumerate() {
            if let Some(i) = items.find(name) {
                new_pos[i] = k;
            }
        }
    }
    let ev: Evaluated = s.evaluated(items, active);
    let masters: Vec<HashSet<usize>> = ctx
        .plugins
        .plugins
        .iter()
        .map(|p| p.masters.iter().filter_map(|m| items.find(m)).collect())
        .collect();
    let plugins: Vec<Option<Arc<Plugin>>> = items
        .names
        .iter()
        .enumerate()
        .map(|(i, name)| if items.active[i] { s.plugin(name) } else { None })
        .collect();

    // DXMod user rules (injected into LOOT as user metadata): (later, earlier) -> rule.
    let mut user_rules: HashMap<(usize, usize), &crate::SortRule> = HashMap::new();
    for r in ctx.rules.iter().filter(|r| r.kind == crate::ItemKind::Plugin) {
        if let (Some(s), Some(t)) = (items.find(&r.subject), items.find(&r.target)) {
            let key = match r.relation {
                crate::Relation::Below => (s, t),
                crate::Relation::Above => (t, s),
            };
            user_rules.insert(key, r);
        }
    }

    type Why = (String, Confidence, String, Option<String>);
    let explained: Vec<Why> = moves
        .par_iter()
        .map(|m| {
            let x = m.from_index;
            let mut inverted: Vec<usize> = active
                .iter()
                .copied()
                .filter(|&y| y != x && ((y < x) != (new_pos[y] < new_pos[x])))
                .collect();
            inverted.sort_by_key(|&y| y.abs_diff(x));
            let pair = |y: usize| if new_pos[y] < new_pos[x] { (y, x) } else { (x, y) };
            let names = &items.names;
            for &y in &inverted {
                let (a, b) = pair(y);
                if let Some(r) = user_rules.get(&(b, a)) {
                    let word = if r.relation == crate::Relation::Below { "ниже" } else { "выше" };
                    let reason = format!("Ваше правило: «{}» {word} «{}»", r.subject, r.target);
                    return (reason, Confidence::High, names[y].clone(), Some(r.id.clone()));
                }
                if masters[b].contains(&a) {
                    return (reason_master(&names[a], &names[b]), Confidence::High, names[y].clone(), None);
                }
                if let Some(&user) = ev.req.get(&(b, a)) {
                    return (reason_req(&names[b], &names[a], user), Confidence::High, names[y].clone(), None);
                }
                if let Some(&true) = ev.after.get(&(b, a)) {
                    return (reason_after(&names[b], &names[a], true), Confidence::High, names[y].clone(), None);
                }
            }
            for &y in &inverted {
                let (a, b) = pair(y);
                if let Some(&false) = ev.after.get(&(b, a)) {
                    let reason = reason_after(&names[b], &names[a], false);
                    return (reason, Confidence::Medium, names[y].clone(), None);
                }
            }
            let mut memo = HashMap::new();
            for &y in &inverted {
                let (a, b) = pair(y);
                if let (Some(ga), Some(gb)) = (ev.group.get(&a), ev.group.get(&b))
                    && ev.group_loads_after(gb, ga, &mut memo)
                {
                    let reason = format!(
                        "По группам LOOT «{}» (группа «{gb}») грузится после «{}» (группа «{ga}»)",
                        names[b], names[a]
                    );
                    return (reason, Confidence::Medium, names[y].clone(), None);
                }
            }
            if let Some(px) = &plugins[x] {
                for &y in inverted.iter().take(200) {
                    if let Some(py) = &plugins[y]
                        && px.do_records_overlap(py).unwrap_or(false)
                    {
                        let reason = format!("Порядок LOOT (пересечение записей с «{}»)", names[y]);
                        return (reason, Confidence::Low, names[y].clone(), None);
                    }
                }
            }
            let other = inverted.first().map(|&y| names[y].clone()).unwrap_or_default();
            ("Порядок LOOT".to_owned(), Confidence::Low, other, None)
        })
        .collect();
    for (m, (reason, confidence, other, rule_id)) in moves.iter_mut().zip(explained) {
        m.reason = reason;
        m.confidence = confidence;
        m.related = if other.is_empty() { Vec::new() } else { vec![other] };
        m.rule_id = rule_id;
        m.selected = selected_for(confidence);
    }
}
