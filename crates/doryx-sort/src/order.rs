//! Explainable minimal reorder.
//!
//! Input: `n` items in their current order (item `i` sits at position `i`), lock flags and
//! "above/below" constraints. Output: a new order that satisfies every kept constraint and
//! moves as few items as possible. An item "moves" when it is not in the set of items that keep
//! their relative order; everything else only shifts because moved items leave or arrive.
//!
//! Guarantees (the minimality is checked against an exhaustive search in the tests):
//! - every kept constraint holds in the new order;
//! - a locked item never moves: constraints that would force one to move are dropped and
//!   reported ([`Reorder::dropped_locked`], `Locked` warnings);
//! - minimal: no order that satisfies the kept constraints keeps a heavier set of items in place.
//!   Locked items weigh more than all free items together, so this means first "no locked item
//!   moves" and then "no other order moves fewer items". Exception: a group too large for the
//!   exact method (see "Limits") is solved by the old heuristic and counted in
//!   [`Reorder::heuristic_groups`]; the first two guarantees still hold for it.
//! - NOT guaranteed: which constraints are dropped. Cycles lose their weakest constraint
//!   (strongest kept first) and a locked item that would move loses the constraints pushing it,
//!   greedily, not a minimal set. Minimality is relative to the constraints that are kept.
//!
//! How:
//! 1. Cycles are broken by dropping the weakest constraint of each cycle (strongest first wins).
//! 2. Items linked by constraints form groups (connected components). Items no constraint
//!    touches never move, and groups do not interact, so each group is solved on its own.
//! 3. In a group, a set S of items can keep its relative order iff no pair a < b of S is "forced
//!    to invert", i.e. b →* a over the constraints (b must end above a). A forced pair clearly
//!    cannot keep its order. Conversely, add chain edges between consecutive S items in current
//!    order: a cycle would need a constraint path from a later S item back to an earlier one, so
//!    without forced pairs the graph stays acyclic and has a topological order that keeps S in
//!    place. The relation a ≺ b ⇔ (a < b ∧ b →* a) is transitive,
//!    a strict partial order, so the heaviest S is a maximum-weight antichain of it. It comes
//!    from a minimum cut (Dinic) on the split bipartite network of the comparable pairs (weighted
//!    Dilworth / König): source → Lᵥ and Rᵥ → sink with the item's weight, Lₐ → R_b unbounded for
//!    a ≺ b; S = {v : Lᵥ on the source side of the cut, Rᵥ not}. Ties between equally small
//!    results are broken deterministically by the minimum cut with the smallest source side;
//!    for a single violated pair that keeps the item that must go up and moves the one that
//!    must go down (as the old "forward" preference did).
//!    - Only items in at least one forced pair take part; all others are kept for free. On a
//!      nearly sorted list that set is tiny. Pairs come from reachability bitsets over it.
//!    - Only the cover pairs of ≺ go into the network, plus unbounded Rᵥ → Lᵥ edges: a closed
//!      source side then still contains R_b whenever it contains Lₐ and a ≺ b, and no minimum
//!      cut of the full network cuts both edges of one item, so the minimum cuts (and the
//!      result) are the same as with every pair, with far fewer edges.
//!    - Shortcut: if the group has a single topological order (each consecutive pair of it is a
//!      constraint, e.g. a full LOOT chain), b →* a just means "b before a in that order", the
//!      poset is two-dimensional and its heaviest antichain is the maximum-weight increasing
//!      subsequence of that order.
//! 4. Kept items keep their relative order. Each moved item goes into the gap between two
//!    consecutive kept items of its group that is nearest to its current place among the gaps
//!    its constraints allow (bounds propagated along constraint paths, see `placed_order`).
//!    The moved items of one gap land together: right before the lower kept item when they all
//!    come from below it (they move up), else right after the upper one.
//! 5. If a locked item would still move (locked items that contradict each other), the
//!    constraints that push it are dropped and the order is rebuilt.
//!
//! Limits: a group with more than [`PAIR_LIMIT`] cover pairs (~32 bytes each in the cut
//! network) or whose reachability bitsets would need more than [`BITSET_WORD_LIMIT`] words falls
//! back to the old heuristic: two stable topological orders (Kahn forward, smallest position
//! first, and backward, largest position last), the maximum-weight increasing subsequence of
//! each, the variant with fewer moves wins. On the real TrueAE build (≈3 700 items, up to
//! ≈22 000 constraints per run) the fallback never triggers. The largest case measured (LOOT
//! style with locked plugins hanging off the LOOT chain) has 3 621 involved items, ≈890 000
//! forced pairs but only ≈36 000 cover pairs, and takes ≈50 ms in a debug build.
//!
//! Every move gets an anchor `after`: the nearest preceding item that does NOT move. Applying
//! moves = remove the moved items, then insert each right after its anchor in `to_index` order.
//! This works for any subset of the moves.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use crate::{
    Confidence, Constraint, ItemKind, Severity, SortMove, SortWarning, WarningKind,
};

/// Most cover pairs of the forced-inversion order (pairs a ≺ b with nothing in between) one
/// group may have for the exact method. The cut network takes about 32 bytes per pair (≈64 MB
/// at the limit). Larger groups use the old heuristic. Forced pairs that are implied by others
/// do not count: they are only scanned as bits.
pub const PAIR_LIMIT: usize = 2_000_000;

/// Most 64-bit words the reachability bitsets of one group may take (≈64 MB). A group of `m`
/// items with `k` of them in forced pairs needs `m * ceil(k / 64)` words.
pub const BITSET_WORD_LIMIT: usize = 8 << 20;

/// Result of [`reorder`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reorder {
    /// The new order as item indices (= current positions).
    pub order: Vec<usize>,
    /// Moved items, in new-order sequence.
    pub moved: Vec<Moved>,
    /// Constraint indices dropped to break cycles.
    pub dropped_cycle: Vec<usize>,
    /// Constraint indices dropped because they would move a locked item.
    pub dropped_locked: Vec<usize>,
    /// Groups too large for the exact method, solved by the old heuristic instead. `0` = the
    /// number of moves is proven minimal for the kept constraints.
    pub heuristic_groups: usize,
}

/// One moved item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub item: usize,
    pub to_index: usize,
    /// Nearest preceding item in the new order that does not move (`None` = top).
    pub after: Option<usize>,
    /// Constraint that explains the move.
    pub cause: Option<usize>,
}

/// Computes the new order. `locked.len()` must be `n`. Constraints pointing outside `0..n`
/// or at the same item are ignored.
pub fn reorder(n: usize, locked: &[bool], constraints: &[Constraint]) -> Reorder {
    // Test-only: `DXMOD_ORDER_HEURISTIC=1` runs the old heuristic, to compare on real data.
    #[cfg(test)]
    if std::env::var_os("DXMOD_ORDER_HEURISTIC").is_some() {
        return reorder_with(n, locked, constraints, &HEURISTIC_ONLY);
    }
    reorder_with(n, locked, constraints, &LIMITS)
}

/// Knobs of the exact method; tests lower them to exercise the fallback.
#[derive(Debug, Clone, Copy)]
struct Limits {
    pairs: usize,
    words: usize,
    unique_shortcut: bool,
    /// Only cover pairs in the cut network (tests compare with every forced pair).
    cover_only: bool,
}

const LIMITS: Limits = Limits {
    pairs: PAIR_LIMIT,
    words: BITSET_WORD_LIMIT,
    unique_shortcut: true,
    cover_only: true,
};

/// Exact method off: every group with a forced pair uses the old heuristic (tests only).
#[cfg(test)]
const HEURISTIC_ONLY: Limits =
    Limits { pairs: 0, words: usize::MAX, unique_shortcut: false, cover_only: true };

fn reorder_with(n: usize, locked: &[bool], constraints: &[Constraint], limits: &Limits) -> Reorder {
    assert_eq!(locked.len(), n, "locked flags must cover every item");
    #[cfg(test)]
    let t0 = std::time::Instant::now();
    let mut active: Vec<bool> = constraints
        .iter()
        .map(|c| c.above < n && c.below < n && c.above != c.below)
        .collect();

    let dropped_cycle = break_cycles(n, constraints, &mut active);

    let mut dropped_locked = Vec::new();
    let r = loop {
        let (seq, stable, heuristic_groups) = plan(n, locked, constraints, &active, limits);
        let moved_locked: Vec<bool> = (0..n).map(|i| locked[i] && !stable[i]).collect();
        if !moved_locked.iter().any(|&m| m) {
            let mut r =
                finish(n, constraints, &active, seq, &stable, dropped_cycle, dropped_locked);
            r.heuristic_groups = heuristic_groups;
            break r;
        }
        // Drop the constraints that push those locked items: first the ones violated in the
        // current order, then (if a longer chain is to blame) every one touching them.
        let touches = |c: &Constraint| moved_locked[c.above] || moved_locked[c.below];
        let mut dropped_any = false;
        for (ci, c) in constraints.iter().enumerate() {
            if active[ci] && touches(c) && c.above > c.below {
                active[ci] = false;
                dropped_locked.push(ci);
                dropped_any = true;
            }
        }
        if !dropped_any {
            for (ci, c) in constraints.iter().enumerate() {
                if active[ci] && touches(c) {
                    active[ci] = false;
                    dropped_locked.push(ci);
                    dropped_any = true;
                }
            }
        }
        if !dropped_any {
            // Unreachable in practice (a locked item can only move because of constraints).
            // Never move it: keep the current order.
            let seq: Vec<usize> = (0..n).collect();
            let stable = vec![true; n];
            break finish(n, constraints, &active, seq, &stable, dropped_cycle, dropped_locked);
        }
    };
    #[cfg(test)]
    if stats_enabled() {
        eprintln!(
            "[order] n={n} constraints={} moved={} dropped_cycle={} dropped_locked={} \
             heuristic_groups={} time={:?}",
            constraints.len(),
            r.moved.len(),
            r.dropped_cycle.len(),
            r.dropped_locked.len(),
            r.heuristic_groups,
            t0.elapsed()
        );
    }
    r
}

/// Test-only measurement output (`DXMOD_ORDER_STATS=1`), used by the read-only real-build runs.
#[cfg(test)]
fn stats_enabled() -> bool {
    std::env::var_os("DXMOD_ORDER_STATS").is_some()
}

/// Builds moves for the UI from a [`Reorder`]. `names[i]` is the name of item `i`.
pub fn to_moves(
    kind: ItemKind,
    names: &[String],
    r: &Reorder,
    constraints: &[Constraint],
) -> Vec<SortMove> {
    r.moved
        .iter()
        .map(|m| {
            let (reason, confidence, related, rule_id) = match m.cause.map(|ci| &constraints[ci]) {
                Some(c) => (c.reason.clone(), c.confidence, c.related.clone(), c.rule_id.clone()),
                None => (
                    "Сдвигается, чтобы освободить место для других перемещений".to_owned(),
                    Confidence::Low,
                    Vec::new(),
                    None,
                ),
            };
            SortMove {
                kind,
                name: names[m.item].clone(),
                from_index: m.item,
                to_index: m.to_index,
                after: m.after.map(|a| names[a].clone()),
                reason,
                confidence,
                related,
                rule_id,
                selected: confidence != Confidence::Low,
            }
        })
        .collect()
}

/// Warnings for the constraints [`reorder`] had to drop.
pub fn warnings(names: &[String], r: &Reorder, constraints: &[Constraint]) -> Vec<SortWarning> {
    let mut out = Vec::new();
    for &ci in &r.dropped_cycle {
        let c = &constraints[ci];
        out.push(SortWarning {
            kind: WarningKind::Cycle,
            severity: Severity::Warning,
            text: format!(
                "Правила противоречат друг другу, одно не применено: «{}» выше «{}» ({})",
                names[c.above], names[c.below], c.reason
            ),
            names: vec![names[c.above].clone(), names[c.below].clone()],
        });
    }
    for &ci in &r.dropped_locked {
        let c = &constraints[ci];
        out.push(SortWarning {
            kind: WarningKind::Locked,
            severity: Severity::Info,
            text: format!(
                "Закреплено, правило не применено: «{}» должен стоять выше «{}» ({})",
                names[c.above], names[c.below], c.reason
            ),
            names: vec![names[c.above].clone(), names[c.below].clone()],
        });
    }
    out
}

/// Outcome of [`apply_moves`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub order: Vec<String>,
    pub applied: usize,
    /// Moves whose item is gone from the list (see [`apply_moves`] for when that is allowed).
    pub skipped: usize,
}

/// Message used when the list changed after the preview.
pub const STALE: &str = "Список изменился после предпросмотра — обновите предпросмотр сортировки";

/// Applies any subset of moves from one preview to the current list (names in current order).
///
/// Every move is checked against `current` before anything is changed; the function is pure and
/// either returns the whole new order or fails with [`STALE`]:
/// - an item still in the list must sit exactly at its `from_index`, otherwise [`STALE`];
/// - an item that is gone from the list is skipped (counted in [`Applied::skipped`]). This only
///   works when its removal does not shift another move: deleting a row moves every row below
///   it up by one, so if any other move of the subset starts below the deleted row, that move's
///   `from_index` no longer matches and the whole apply is rejected with [`STALE`]. In practice
///   a vanished item is skipped only when it sat below every other move of the subset (or when
///   other edits happen to restore those positions);
/// - the same item twice, or an anchor (`after`) that is gone from the list, is [`STALE`].
///
/// Only the moved items and the anchors are checked; rows that do not move are not compared.
pub fn apply_moves(current: &[String], moves: &[SortMove]) -> Result<Applied, String> {
    let pos: HashMap<&str, usize> =
        current.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let mut valid: Vec<&SortMove> = Vec::with_capacity(moves.len());
    let mut skipped = 0;
    for m in moves {
        match pos.get(m.name.as_str()) {
            Some(&p) if p == m.from_index => valid.push(m),
            Some(_) => return Err(STALE.to_owned()),
            None => skipped += 1,
        }
    }
    let moving: HashSet<&str> = valid.iter().map(|m| m.name.as_str()).collect();
    if moving.len() != valid.len() {
        return Err(STALE.to_owned());
    }
    let mut list: Vec<String> =
        current.iter().filter(|n| !moving.contains(n.as_str())).cloned().collect();
    valid.sort_by_key(|m| m.to_index);
    // Several moves can share an anchor: each one goes after the previous one.
    let mut last_after: HashMap<Option<&str>, String> = HashMap::new();
    for m in &valid {
        let key = m.after.as_deref();
        let target = last_after.get(&key).cloned().or_else(|| m.after.clone());
        let at = match &target {
            None => 0,
            Some(a) => match list.iter().position(|x| x == a) {
                Some(p) => p + 1,
                None => return Err(STALE.to_owned()),
            },
        };
        list.insert(at, m.name.clone());
        last_after.insert(key, m.name.clone());
    }
    Ok(Applied { order: list, applied: valid.len(), skipped })
}

// ---------------------------------------------------------------------------------------------

/// Drops the weakest constraint of every cycle. Returns the dropped indices.
fn break_cycles(n: usize, constraints: &[Constraint], active: &mut [bool]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..constraints.len()).filter(|&i| active[i]).collect();
    idx.sort_by_key(|&i| (Reverse(constraints[i].confidence), i));
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut seen = vec![0u32; n];
    let mut stamp = 0u32;
    let mut stack = Vec::new();
    let mut dropped = Vec::new();
    for ci in idx {
        let c = &constraints[ci];
        stamp += 1;
        if reaches(&succ, c.below, c.above, &mut seen, stamp, &mut stack) {
            active[ci] = false;
            dropped.push(ci);
        } else {
            succ[c.above].push(c.below);
        }
    }
    dropped.sort_unstable();
    dropped
}

/// Is `to` reachable from `from`?
fn reaches(
    succ: &[Vec<usize>],
    from: usize,
    to: usize,
    seen: &mut [u32],
    stamp: u32,
    stack: &mut Vec<usize>,
) -> bool {
    stack.clear();
    stack.push(from);
    seen[from] = stamp;
    while let Some(v) = stack.pop() {
        if v == to {
            return true;
        }
        for &w in &succ[v] {
            if seen[w] != stamp {
                seen[w] = stamp;
                stack.push(w);
            }
        }
    }
    false
}

/// The new order, the stable flags and the number of groups solved by the heuristic. Each group
/// of items linked by constraints (connected component) is solved on its own; items no
/// constraint touches never move. Moved items land between the neighbouring stable items of
/// their own group, as close to their current place as possible.
fn plan(
    n: usize,
    locked: &[bool],
    constraints: &[Constraint],
    active: &[bool],
    limits: &Limits,
) -> (Vec<usize>, Vec<bool>, usize) {
    // Union-find over active constraints.
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut touched = vec![false; n];
    for (ci, c) in constraints.iter().enumerate() {
        if active[ci] {
            let (a, b) = (find(&mut parent, c.above), find(&mut parent, c.below));
            if a != b {
                parent[a] = b;
            }
            touched[c.above] = true;
            touched[c.below] = true;
        }
    }
    // Groups, items in current order.
    let mut group_of_root = vec![usize::MAX; n];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in (0..n).filter(|&i| touched[i]) {
        let r = find(&mut parent, i);
        if group_of_root[r] == usize::MAX {
            group_of_root[r] = groups.len();
            groups.push(Vec::new());
        }
        groups[group_of_root[r]].push(i);
    }
    let mut group_cons: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    for (ci, c) in constraints.iter().enumerate() {
        if active[ci] {
            group_cons[group_of_root[find(&mut parent, c.above)]].push(ci);
        }
    }

    let mut stable = vec![true; n];
    let mut heuristic_groups = 0;
    let mut after_list: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut before_list: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut local = vec![usize::MAX; n];
    for (g, items) in groups.iter().enumerate() {
        // Local index = rank in the current order, so sequences hold local positions.
        for (li, &it) in items.iter().enumerate() {
            local[it] = li;
        }
        let m = items.len();
        let mut succ: Vec<Vec<usize>> = vec![Vec::new(); m];
        let mut pred: Vec<Vec<usize>> = vec![Vec::new(); m];
        for &ci in &group_cons[g] {
            let (a, b) = (local[constraints[ci].above], local[constraints[ci].below]);
            succ[a].push(b);
            pred[b].push(a);
        }
        let lock_local: Vec<bool> = items.iter().map(|&i| locked[i]).collect();
        let forward = kahn(m, &succ, &pred, false);
        let exact = exact_stable(&succ, &pred, &forward, &lock_local, limits)
            .and_then(|st| placed_order(&succ, &pred, &forward, &st).map(|seq| (seq, st)));
        let (seq, st) = match exact {
            Some(x) => x,
            None => {
                heuristic_groups += 1;
                heuristic(&succ, &pred, forward, &lock_local)
            }
        };

        // Moved items between two stable items P and F of the group may go anywhere between
        // them. Take the spot nearest to where they are now: right before F when they all
        // come from below F (they move up), else right after P (they move down).
        let mut prev_stable: Option<usize> = None;
        let mut window: Vec<usize> = Vec::new();
        for &l in &seq {
            let it = items[l];
            if !st[l] {
                stable[it] = false;
                window.push(it);
                continue;
            }
            if !window.is_empty() {
                let from_below = window.iter().all(|&w| w > it);
                match prev_stable {
                    Some(p) if !from_below => after_list[p].append(&mut window),
                    _ => before_list[it].append(&mut window),
                }
            }
            prev_stable = Some(it);
        }
        if !window.is_empty() {
            let p = prev_stable.expect("a group always keeps one stable item");
            after_list[p].append(&mut window);
        }
    }

    let mut order = Vec::with_capacity(n);
    for i in 0..n {
        if stable[i] {
            order.extend_from_slice(&before_list[i]);
            order.push(i);
            order.extend_from_slice(&after_list[i]);
        }
    }
    (order, stable, heuristic_groups)
}

/// The heaviest set of group items that can keep their relative order (flags by local index),
/// exactly: a maximum-weight antichain of the forced-inversion order (see the module header).
/// `topo` is any topological order of the group. `None` = the group exceeds `limits`.
fn exact_stable(
    succ: &[Vec<usize>],
    pred: &[Vec<usize>],
    topo: &[usize],
    locked: &[bool],
    limits: &Limits,
) -> Option<Vec<bool>> {
    let m = topo.len();
    // A single topological order: the poset is two-dimensional and the maximum-weight
    // increasing subsequence of that order is exact.
    if limits.unique_shortcut && topo.windows(2).all(|w| succ[w[0]].contains(&w[1])) {
        #[cfg(test)]
        if stats_enabled() && m > 2 {
            eprintln!("[order]   group m={m}: single topological order");
        }
        return Some(stable_set(topo, locked).0);
    }

    // Items in at least one forced pair: v reaches a smaller position (v is the upper end b of
    // a pair) or a larger position reaches v (v is the lower end a).
    let mut min_desc = vec![usize::MAX; m];
    for &v in topo.iter().rev() {
        min_desc[v] = succ[v].iter().fold(usize::MAX, |acc, &w| acc.min(w).min(min_desc[w]));
    }
    let mut max_anc = vec![0usize; m];
    for &v in topo {
        max_anc[v] = pred[v].iter().fold(0, |acc, &p| acc.max(p).max(max_anc[p]));
    }
    let mut idx = vec![usize::MAX; m];
    let mut ids: Vec<usize> = Vec::new();
    for v in 0..m {
        if min_desc[v] < v || max_anc[v] > v {
            idx[v] = ids.len();
            ids.push(v);
        }
    }
    let mut stable = vec![true; m];
    let k = ids.len();
    if k == 0 {
        return Some(stable);
    }

    // reach[v] = involved items strictly below v in the constraint graph, as a bitset over
    // `ids` (which is in current order, so "smaller position" = "smaller bit").
    let words = k.div_ceil(64);
    if m.checked_mul(words)? > limits.words {
        return None;
    }
    let mut bits = vec![0u64; m * words];
    for &v in topo.iter().rev() {
        for &w in &succ[v] {
            for i in 0..words {
                let x = bits[w * words + i];
                bits[v * words + i] |= x;
            }
            if idx[w] != usize::MAX {
                bits[v * words + idx[w] / 64] |= 1u64 << (idx[w] % 64);
            }
        }
    }
    // Down(b) = the involved items a with a ≺ b = the bits of b's row below b's own bit j.
    let row = |j: usize| &bits[ids[j] * words..(ids[j] + 1) * words];
    let down_word = |j: usize, wi: usize| match (wi == j / 64, j % 64) {
        (false, _) => row(j)[wi],
        (true, bit) => row(j)[wi] & ((1u64 << bit) - 1),
    };
    // Pairs for the cut. With the unbounded Rᵥ → Lᵥ edges below, any set of pairs whose
    // transitive closure is ≺ gives the same minimum cuts as all of ≺ (a closed source side
    // then contains R_b whenever it contains Lₐ and a ≺ b). So only the cover pairs are used:
    // scanning Down(b) from the largest position down, a is needed only if it is not already
    // below a chosen c (a ≺ c ≺ b). A full LOOT-like list has ~10⁶ forced pairs but few covers.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut acc = vec![0u64; words];
    for j in 0..k {
        let top = j / 64;
        acc[..=top].fill(0);
        for wi in (0..=top).rev() {
            let mut x = down_word(j, wi);
            while x != 0 {
                let bit = 63 - x.leading_zeros() as usize;
                x &= !(1u64 << bit);
                if limits.cover_only && (acc[wi] >> bit) & 1 == 1 {
                    continue;
                }
                let a = wi * 64 + bit;
                pairs.push((a, j));
                if pairs.len() > limits.pairs {
                    return None;
                }
                // Down(a) lies below a; higher bits of that word are never looked at again.
                for (dst, &src) in acc.iter_mut().zip(row(a)).take(a / 64 + 1) {
                    *dst |= src;
                }
            }
        }
    }

    // Split network: s = 0, t = 1, L_j = 2 + j, R_j = 2 + k + j.
    let big = k as u64 + 1;
    let weight = |v: usize| if locked[v] { big } else { 1 };
    let mut net = Network::new(2 * k + 2, 3 * k + pairs.len());
    for (j, &v) in ids.iter().enumerate() {
        net.add(0, 2 + j, weight(v));
        net.add(2 + k + j, 1, weight(v));
        net.add(2 + k + j, 2 + j, INF);
    }
    for &(a, b) in &pairs {
        net.add(2 + a, 2 + k + b, INF);
    }
    let source_side = net.min_cut(0, 1);
    for (j, &v) in ids.iter().enumerate() {
        stable[v] = source_side[2 + j] && !source_side[2 + k + j];
    }
    #[cfg(test)]
    if stats_enabled() {
        let forced: usize = (0..k)
            .map(|j| (0..=j / 64).map(|wi| down_word(j, wi).count_ones() as usize).sum::<usize>())
            .sum();
        eprintln!(
            "[order]   group m={m} involved={k} forced_pairs={forced} cover_pairs={} kept={}",
            pairs.len(),
            stable.iter().filter(|&&s| s).count()
        );
    }
    Some(stable)
}

/// The group's order for the stable flags `stable`: stable items keep their current relative
/// order and each moved item goes into a gap between two consecutive stable items, the gap
/// nearest to where it is now that its constraints allow. `topo` is any topological order of the
/// group; it orders moved items that share a gap. `None` only if the result broke a constraint,
/// which a valid stable set rules out (the caller then falls back to the heuristic).
///
/// Gap `g` = after the `g`-th stable item (0 = above all of them). For a moved item: `ideal` =
/// the gap it sits in now, `lo` = one past its lowest stable ancestor, `hi` = its highest stable
/// descendant (both through any constraint path). `lo <= hi` because two stable items linked by
/// a path are in current order. It takes `ideal` clamped to `[lo, hi]`, then at least the gap of
/// every moved item that must be above it (that keeps it `<= hi`, since `hi` only grows along
/// constraints). Sorting by (gap, moved before the stable item closing the gap, `topo` rank)
/// then satisfies every constraint.
fn placed_order(
    succ: &[Vec<usize>],
    pred: &[Vec<usize>],
    topo: &[usize],
    stable: &[bool],
) -> Option<Vec<usize>> {
    let m = topo.len();
    // Stable item: its rank among stable items. Moved item: the gap it sits in now.
    let mut gap = vec![0usize; m];
    let mut q = 0;
    for v in 0..m {
        gap[v] = q;
        q += usize::from(stable[v]);
    }
    let mut lo = vec![0usize; m];
    for &v in topo.iter().filter(|&&v| !stable[v]) {
        lo[v] =
            pred[v].iter().map(|&u| if stable[u] { gap[u] + 1 } else { lo[u] }).max().unwrap_or(0);
    }
    let mut hi = vec![q; m];
    for &v in topo.iter().rev().filter(|&&v| !stable[v]) {
        hi[v] = succ[v].iter().map(|&w| if stable[w] { gap[w] } else { hi[w] }).min().unwrap_or(q);
    }
    for &v in topo.iter().filter(|&&v| !stable[v]) {
        let after_moved = pred[v].iter().filter(|&&u| !stable[u]).map(|&u| gap[u]).max();
        gap[v] = gap[v].max(lo[v]).min(hi[v]).max(after_moved.unwrap_or(0));
    }
    let mut rank = vec![0usize; m];
    for (i, &v) in topo.iter().enumerate() {
        rank[v] = i;
    }
    let mut seq: Vec<usize> = (0..m).collect();
    seq.sort_unstable_by_key(|&v| (gap[v], stable[v], rank[v]));
    let mut at = vec![0usize; m];
    for (i, &v) in seq.iter().enumerate() {
        at[v] = i;
    }
    let valid = (0..m).all(|u| succ[u].iter().all(|&w| at[u] < at[w]));
    debug_assert!(valid, "placement must satisfy every constraint");
    valid.then_some(seq)
}

/// The old heuristic (fallback for groups over the limits): forward or backward Kahn,
/// whichever keeps the heavier increasing subsequence.
fn heuristic(
    succ: &[Vec<usize>],
    pred: &[Vec<usize>],
    forward: Vec<usize>,
    locked: &[bool],
) -> (Vec<usize>, Vec<bool>) {
    let backward = kahn(succ.len(), succ, pred, true);
    let (fs, fcost) = stable_set(&forward, locked);
    let (bs, bcost) = stable_set(&backward, locked);
    if bcost < fcost { (backward, bs) } else { (forward, fs) }
}

/// Stable topological order. Forward: emit the smallest available position first.
/// Backward: build from the bottom, emitting the largest available position last-first.
fn kahn(n: usize, succ: &[Vec<usize>], pred: &[Vec<usize>], backward: bool) -> Vec<usize> {
    let mut out = Vec::with_capacity(n);
    if !backward {
        let mut indeg: Vec<usize> = pred.iter().map(Vec::len).collect();
        let mut heap: BinaryHeap<Reverse<usize>> =
            (0..n).filter(|&i| indeg[i] == 0).map(Reverse).collect();
        while let Some(Reverse(v)) = heap.pop() {
            out.push(v);
            for &w in &succ[v] {
                indeg[w] -= 1;
                if indeg[w] == 0 {
                    heap.push(Reverse(w));
                }
            }
        }
    } else {
        let mut outdeg: Vec<usize> = succ.iter().map(Vec::len).collect();
        let mut heap: BinaryHeap<usize> = (0..n).filter(|&i| outdeg[i] == 0).collect();
        while let Some(v) = heap.pop() {
            out.push(v);
            for &w in &pred[v] {
                outdeg[w] -= 1;
                if outdeg[w] == 0 {
                    heap.push(w);
                }
            }
        }
        out.reverse();
    }
    debug_assert_eq!(out.len(), n, "constraints must be acyclic here");
    out
}

/// Maximum-weight increasing subsequence of `seq` (values are current positions). Locked items
/// weigh more than all free items together. Returns `(stable flags by item, cost of moves)`.
fn stable_set(seq: &[usize], locked: &[bool]) -> (Vec<bool>, u64) {
    let n = seq.len();
    let big = n as u64 + 1;
    let weight = |v: usize| if locked[v] { big } else { 1 };
    // Fenwick tree over values for prefix maximum of (best weight, position in seq).
    let mut tree: Vec<(u64, usize)> = vec![(0, usize::MAX); n + 1];
    let mut parent = vec![usize::MAX; n];
    let mut best_end = (0u64, usize::MAX);
    for (k, &v) in seq.iter().enumerate() {
        // best over values < v
        let mut q = (0u64, usize::MAX);
        let mut i = v;
        while i > 0 {
            if tree[i].0 > q.0 {
                q = tree[i];
            }
            i &= i - 1;
        }
        let cur = q.0 + weight(v);
        parent[k] = q.1;
        let mut i = v + 1;
        while i <= n {
            if cur > tree[i].0 {
                tree[i] = (cur, k);
            }
            i += i.isolate_lowest_one();
        }
        if cur > best_end.0 {
            best_end = (cur, k);
        }
    }
    let mut stable = vec![false; n];
    let mut k = best_end.1;
    while k != usize::MAX {
        stable[seq[k]] = true;
        k = parent[k];
    }
    let cost = (0..n).filter(|&v| !stable[v]).map(weight).sum();
    (stable, cost)
}

/// Capacity of the pair edges: never part of a minimum cut.
const INF: u64 = u64::MAX / 4;

/// Flow network for the minimum cut. Edge `e` and its residual twin are `e` and `e ^ 1`, so the
/// tail of `e` is `to[e ^ 1]`.
struct Network {
    deg: Vec<u32>,
    to: Vec<u32>,
    cap: Vec<u64>,
}

impl Network {
    fn new(nodes: usize, edges: usize) -> Self {
        Network {
            deg: vec![0; nodes],
            to: Vec::with_capacity(2 * edges),
            cap: Vec::with_capacity(2 * edges),
        }
    }

    fn add(&mut self, a: usize, b: usize, cap: u64) {
        self.to.extend([b as u32, a as u32]);
        self.cap.extend([cap, 0]);
        self.deg[a] += 1;
        self.deg[b] += 1;
    }

    /// Maximum flow from `s` to `t` (Dinic, iterative so long augmenting paths cannot overflow
    /// the stack). Returns the nodes `s` still reaches in the residual network: the source side
    /// of the minimum cut with the smallest source side (the same for every maximum flow).
    fn min_cut(self, s: usize, t: usize) -> Vec<bool> {
        let Network { deg, to, mut cap } = self;
        let nodes = deg.len();
        let mut start = vec![0usize; nodes + 1];
        for v in 0..nodes {
            start[v + 1] = start[v] + deg[v] as usize;
        }
        let mut fill = start.clone();
        let mut adj = vec![0u32; to.len()];
        for e in 0..to.len() {
            let from = to[e ^ 1] as usize;
            adj[fill[from]] = e as u32;
            fill[from] += 1;
        }
        drop(fill);
        let mut level = vec![u32::MAX; nodes];
        let mut it = vec![0usize; nodes];
        let mut queue: Vec<usize> = Vec::with_capacity(nodes);
        let mut path: Vec<usize> = Vec::new();
        loop {
            level.fill(u32::MAX);
            level[s] = 0;
            queue.clear();
            queue.push(s);
            let mut head = 0;
            while head < queue.len() {
                let v = queue[head];
                head += 1;
                for &e in &adj[start[v]..start[v + 1]] {
                    let w = to[e as usize] as usize;
                    if cap[e as usize] > 0 && level[w] == u32::MAX {
                        level[w] = level[v] + 1;
                        queue.push(w);
                    }
                }
            }
            if level[t] == u32::MAX {
                // `level` now marks exactly what the source reaches in the final residual network.
                return level.iter().map(|&l| l != u32::MAX).collect();
            }
            it.copy_from_slice(&start[..nodes]);
            path.clear();
            let mut v = s;
            loop {
                if v == t {
                    let f = path.iter().map(|&e| cap[e]).min().unwrap_or(0);
                    for &e in &path {
                        cap[e] -= f;
                        cap[e ^ 1] += f;
                    }
                    // Back to the tail of the first saturated edge.
                    let j = path.iter().position(|&e| cap[e] == 0).unwrap_or(0);
                    v = to[path[j] ^ 1] as usize;
                    path.truncate(j);
                    continue;
                }
                let mut advanced = false;
                while it[v] < start[v + 1] {
                    let e = adj[it[v]] as usize;
                    let w = to[e] as usize;
                    if cap[e] > 0 && level[w] == level[v] + 1 {
                        path.push(e);
                        v = w;
                        advanced = true;
                        break;
                    }
                    it[v] += 1;
                }
                if !advanced {
                    // Dead end: retreat and skip the edge that led here.
                    let Some(e) = path.pop() else { break };
                    v = to[e ^ 1] as usize;
                    it[v] += 1;
                }
            }
        }
    }
}

fn finish(
    n: usize,
    constraints: &[Constraint],
    active: &[bool],
    seq: Vec<usize>,
    stable: &[bool],
    dropped_cycle: Vec<usize>,
    mut dropped_locked: Vec<usize>,
) -> Reorder {
    let mut by_item: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ci, c) in constraints.iter().enumerate() {
        if active[ci] {
            by_item[c.above].push(ci);
            by_item[c.below].push(ci);
        }
    }
    let mut moved = Vec::new();
    let mut last_stable = None;
    for (k, &item) in seq.iter().enumerate() {
        if stable[item] {
            last_stable = Some(item);
            continue;
        }
        moved.push(Moved {
            item,
            to_index: k,
            after: last_stable,
            cause: cause_of(item, &by_item[item], constraints, stable),
        });
    }
    dropped_locked.sort_unstable();
    dropped_locked.dedup();
    Reorder { order: seq, moved, dropped_cycle, dropped_locked, heuristic_groups: 0 }
}

/// The constraint that best explains why `item` moves: one violated in the current order that
/// `item` itself fixes (strongest first), else one tying it to another moved item.
fn cause_of(
    item: usize,
    cands: &[usize],
    constraints: &[Constraint],
    stable: &[bool],
) -> Option<usize> {
    let pick = |filter: &dyn Fn(&Constraint) -> bool| {
        cands
            .iter()
            .copied()
            .filter(|&ci| filter(&constraints[ci]))
            .max_by_key(|&ci| (constraints[ci].confidence, Reverse(ci)))
    };
    pick(&|c| c.above > c.below)
        .or_else(|| pick(&|c| !stable[if c.above == item { c.below } else { c.above }]))
        .or_else(|| pick(&|_| true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(above: usize, below: usize, conf: Confidence, reason: &str) -> Constraint {
        Constraint {
            above,
            below,
            confidence: conf,
            reason: reason.to_owned(),
            related: vec![],
            rule_id: None,
        }
    }

    fn names(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("m{i}")).collect()
    }

    fn check_all(n: usize, locked: &[bool], cs: &[Constraint]) -> (Reorder, Vec<String>) {
        check_with(n, locked, cs, &LIMITS)
    }

    /// Runs the reorder and checks everything that must hold whatever the limits: applying all
    /// moves gives the new order, kept constraints hold, locked items stay, stable items keep
    /// their relative order.
    fn check_with(
        n: usize,
        locked: &[bool],
        cs: &[Constraint],
        limits: &Limits,
    ) -> (Reorder, Vec<String>) {
        let r = reorder_with(n, locked, cs, limits);
        let ns = names(n);
        let moves = to_moves(ItemKind::Mod, &ns, &r, cs);
        let applied = apply_moves(&ns, &moves).unwrap();
        let expected: Vec<String> = r.order.iter().map(|&i| ns[i].clone()).collect();
        assert_eq!(applied.order, expected, "applying all moves must give the new order");
        // every kept constraint holds
        let pos: HashMap<&str, usize> =
            applied.order.iter().enumerate().map(|(i, s)| (s.as_str(), i)).collect();
        for (ci, k) in cs.iter().enumerate() {
            let ignored = k.above == k.below; // reorder ignores self-constraints
            if ignored || r.dropped_cycle.contains(&ci) || r.dropped_locked.contains(&ci) {
                continue;
            }
            assert!(pos[ns[k.above].as_str()] < pos[ns[k.below].as_str()], "constraint {ci}");
        }
        for (i, &l) in locked.iter().enumerate() {
            if l {
                assert!(r.moved.iter().all(|m| m.item != i), "locked item {i} moved");
            }
        }
        let moved: HashSet<usize> = r.moved.iter().map(|m| m.item).collect();
        let kept: Vec<usize> = r.order.iter().copied().filter(|i| !moved.contains(i)).collect();
        assert!(kept.windows(2).all(|w| w[0] < w[1]), "stable items must keep their order");
        (r, applied.order)
    }

    /// Small deterministic generator (xorshift64*).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() >> 33) as usize % n
        }
    }

    /// Exhaustive minimum over ALL orders that satisfy `kept`, independent of the antichain
    /// argument: dynamic programming over (set of items placed so far, last item kept in place).
    /// Kept items must appear in increasing current position; every other item counts as a
    /// move with its weight (locked items weigh more than all free items together).
    fn oracle(n: usize, locked: &[bool], kept: &[&Constraint]) -> u64 {
        let big = n as u64 + 1;
        let w = |i: usize| if locked[i] { big } else { 1 };
        let total: u64 = (0..n).map(w).sum();
        let mut need = vec![0usize; n];
        for k in kept {
            need[k.below] |= 1 << k.above;
        }
        let full = (1usize << n) - 1;
        // best[mask][last], last == n: nothing kept yet
        let mut best = vec![vec![None::<u64>; n + 1]; full + 1];
        best[0][n] = Some(0);
        fn upd(slot: &mut Option<u64>, v: u64) {
            if slot.is_none_or(|s| s < v) {
                *slot = Some(v);
            }
        }
        for mask in 0..=full {
            for last in 0..=n {
                let Some(v) = best[mask][last] else { continue };
                for x in (0..n).filter(|&x| (mask >> x) & 1 == 0 && need[x] & !mask == 0) {
                    let next = mask | 1 << x;
                    upd(&mut best[next][last], v); // x moves
                    if last == n || x > last {
                        upd(&mut best[next][x], v + w(x)); // x keeps its place
                    }
                }
            }
        }
        total - best[full].iter().flatten().max().expect("kept constraints are acyclic")
    }

    fn weighted_moves(n: usize, locked: &[bool], r: &Reorder) -> u64 {
        let big = n as u64 + 1;
        r.moved.iter().map(|m| if locked[m.item] { big } else { 1 }).sum()
    }

    #[test]
    fn no_constraints_no_moves() {
        let (r, _) = check_all(5, &[false; 5], &[]);
        assert!(r.moved.is_empty());
        assert_eq!(r.order, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn satisfied_constraints_no_moves() {
        let cs = [c(0, 3, Confidence::High, "ok"), c(1, 2, Confidence::Low, "ok")];
        let (r, _) = check_all(5, &[false; 5], &cs);
        assert!(r.moved.is_empty());
    }

    #[test]
    fn patch_moves_below_target_with_anchor_and_reason() {
        // m1 is a patch for m3 and must be below it.
        let cs = [c(3, 1, Confidence::High, "Патч ниже цели")];
        let (r, order) = check_all(5, &[false; 5], &cs);
        assert_eq!(order, ["m0", "m2", "m3", "m1", "m4"]);
        assert_eq!(r.moved.len(), 1);
        let moves = to_moves(ItemKind::Mod, &names(5), &r, &cs);
        assert_eq!(moves[0].name, "m1");
        assert_eq!(moves[0].after.as_deref(), Some("m3"));
        assert_eq!(moves[0].reason, "Патч ниже цели");
        assert_eq!((moves[0].from_index, moves[0].to_index), (1, 3));
        assert!(moves[0].selected);
    }

    #[test]
    fn locked_item_stays_and_other_side_moves_up() {
        // m4 must be above m1, m1 is locked: m4 moves up instead of m1 moving down.
        let mut locked = [false; 6];
        locked[1] = true;
        let cs = [c(4, 1, Confidence::High, "выше")];
        let (r, order) = check_all(6, &locked, &cs);
        assert_eq!(order, ["m0", "m4", "m1", "m2", "m3", "m5"]);
        assert_eq!(r.moved.len(), 1);
        assert_eq!(r.moved[0].item, 4);
        assert_eq!(r.moved[0].after, Some(0));
    }

    #[test]
    fn direction_is_chosen_per_group() {
        // Group A: m5 must be above locked m1 -> m5 moves up.
        // Group B (independent): m2 must be below m6 -> m2 moves down (not m6 up).
        let mut locked = [false; 8];
        locked[1] = true;
        let cs = [c(5, 1, Confidence::High, "a"), c(6, 2, Confidence::High, "b")];
        let (r, order) = check_all(8, &locked, &cs);
        assert_eq!(order, ["m0", "m5", "m1", "m3", "m4", "m6", "m2", "m7"]);
        let moved: Vec<usize> = r.moved.iter().map(|m| m.item).collect();
        assert_eq!(moved, [5, 2]);
    }

    #[test]
    fn moved_item_lands_nearest_to_its_place() {
        // m5 must be between locked m1 and locked m3: it goes right before m3, not after m1.
        let mut locked = [false; 7];
        locked[1] = true;
        locked[3] = true;
        let cs = [c(1, 5, Confidence::High, "a"), c(5, 3, Confidence::High, "b")];
        let (r, order) = check_all(7, &locked, &cs);
        assert_eq!(order, ["m0", "m1", "m2", "m5", "m3", "m4", "m6"]);
        assert_eq!(r.moved.len(), 1);
        assert_eq!(r.moved[0].after, Some(2));
    }

    #[test]
    fn moved_item_is_not_pulled_up_by_a_blocked_neighbour() {
        // m0 is a master of everything. m8 must be above m1 (and so above m2, m3), m6 must be
        // above m4 and m5: the minimum moves m8 and m6 up. m6 belongs right before m4, even
        // though the kept items after m0 wait for m8 (the real-build case of «Lux.esp»).
        let mut cs: Vec<Constraint> =
            (1..10).map(|i| c(0, i, Confidence::High, "master")).collect();
        for (a, b) in [(8, 1), (1, 2), (1, 3), (6, 4), (6, 5)] {
            cs.push(c(a, b, Confidence::Medium, "r"));
        }
        let (r, order) = check_all(10, &[false; 10], &cs);
        assert_eq!(order, ["m0", "m8", "m1", "m2", "m3", "m6", "m4", "m5", "m7", "m9"]);
        let moved: Vec<(usize, Option<usize>)> =
            r.moved.iter().map(|m| (m.item, m.after)).collect();
        assert_eq!(moved, [(8, Some(0)), (6, Some(3))]);
    }

    #[test]
    fn both_locked_constraint_is_dropped() {
        let cs = [c(3, 1, Confidence::High, "нельзя")];
        let (r, order) = check_all(4, &[false, true, false, true], &cs);
        assert_eq!(order, ["m0", "m1", "m2", "m3"]);
        assert_eq!(r.dropped_locked, vec![0]);
        let w = warnings(&names(4), &r, &cs);
        assert_eq!(w[0].kind, WarningKind::Locked);
    }

    #[test]
    fn cycle_drops_the_weakest() {
        let cs = [c(0, 2, Confidence::Low, "слабое"), c(2, 0, Confidence::High, "сильное")];
        let (r, order) = check_all(3, &[false; 3], &cs);
        assert_eq!(r.dropped_cycle, vec![0]);
        assert_eq!(order, ["m1", "m2", "m0"]);
        let w = warnings(&names(3), &r, &cs);
        assert_eq!(w[0].kind, WarningKind::Cycle);
    }

    #[test]
    fn chain_keeps_constraints() {
        // m0 below m1, m1 below m2  =>  m2, m1, m0
        let cs = [c(1, 0, Confidence::Medium, "a"), c(2, 1, Confidence::Medium, "b")];
        let (r, order) = check_all(3, &[false; 3], &cs);
        assert_eq!(order, ["m2", "m1", "m0"]);
        assert_eq!(r.moved.len(), 2);
    }

    #[test]
    fn subset_apply_and_shared_anchor() {
        // m0 and m1 both must go below m4 (locked, so it cannot simply move up)
        // => both anchored after m4 in that order.
        let cs = [c(4, 0, Confidence::High, "x"), c(4, 1, Confidence::Low, "y")];
        let ns = names(6);
        let mut locked = [false; 6];
        locked[4] = true;
        let r = reorder(6, &locked, &cs);
        let moves = to_moves(ItemKind::Mod, &ns, &r, &cs);
        assert_eq!(moves.len(), 2);
        assert!(moves.iter().all(|m| m.after.as_deref() == Some("m4")));
        let all = apply_moves(&ns, &moves).unwrap();
        assert_eq!(all.order, ["m2", "m3", "m4", "m0", "m1", "m5"]);
        // only the selected (high) one
        let sel: Vec<SortMove> = moves.iter().filter(|m| m.selected).cloned().collect();
        assert_eq!(sel.len(), 1);
        let part = apply_moves(&ns, &sel).unwrap();
        assert_eq!(part.order, ["m1", "m2", "m3", "m4", "m0", "m5"]);
    }

    #[test]
    fn stale_preview_is_rejected() {
        let cs = [c(3, 1, Confidence::High, "p")];
        let ns = names(5);
        let r = reorder(5, &[false; 5], &cs);
        let moves = to_moves(ItemKind::Mod, &ns, &r, &cs);
        let mut changed = ns.clone();
        changed.swap(0, 1);
        assert_eq!(apply_moves(&changed, &moves).unwrap_err(), STALE);
        // item gone: skipped, not an error
        let gone: Vec<String> = ns.iter().filter(|n| *n != "m1").cloned().collect();
        let res = apply_moves(&gone, &moves).unwrap();
        assert_eq!((res.applied, res.skipped), (0, 1));
    }

    #[test]
    fn vanished_item_is_skipped_only_when_nothing_below_shifts() {
        // Two independent moves: m1 below m3, m5 below m7.
        let cs = [c(3, 1, Confidence::High, "a"), c(7, 5, Confidence::High, "b")];
        let ns = names(9);
        let r = reorder(9, &[false; 9], &cs);
        let moves = to_moves(ItemKind::Mod, &ns, &r, &cs);
        assert_eq!(moves.len(), 2);
        // m5 (the lower move) vanished: m1 above it keeps its from_index -> skipped.
        let gone5: Vec<String> = ns.iter().filter(|n| *n != "m5").cloned().collect();
        let res = apply_moves(&gone5, &moves).unwrap();
        assert_eq!((res.applied, res.skipped), (1, 1));
        assert_eq!(res.order, ["m0", "m2", "m3", "m1", "m4", "m6", "m7", "m8"]);
        // m1 (the upper move) vanished: m5 shifts up by one -> the whole apply is stale.
        let gone1: Vec<String> = ns.iter().filter(|n| *n != "m1").cloned().collect();
        assert_eq!(apply_moves(&gone1, &moves).unwrap_err(), STALE);
    }

    #[test]
    fn big_list_is_fast_and_correct() {
        // 4000 items, 3000 random-ish constraints over a sparse graph.
        let n = 4000;
        let mut cs = Vec::new();
        let mut x: u64 = 12345;
        for _ in 0..3000 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let a = (x >> 33) as usize % n;
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let b = (x >> 33) as usize % n;
            cs.push(c(a, b, Confidence::Medium, "r"));
        }
        let mut locked = vec![false; n];
        for i in (0..n).step_by(97) {
            locked[i] = true;
        }
        let t = std::time::Instant::now();
        let (r, _) = check_all(n, &locked, &cs);
        assert!(t.elapsed().as_secs_f64() < 5.0, "too slow: {:?}", t.elapsed());
        assert_eq!(r.heuristic_groups, 0);
        // The heuristic moves locked items more often and then drops more constraints
        // (here 15 instead of 2), so compare only when both kept the same constraints.
        let h = reorder_with(n, &locked, &cs, &HEURISTIC_ONLY);
        assert!(r.dropped_locked.len() <= h.dropped_locked.len());
        if h.dropped_locked == r.dropped_locked {
            assert!(weighted_moves(n, &locked, &r) <= weighted_moves(n, &locked, &h));
        }
    }

    /// The supervisor's counterexample: forward and backward Kahn both give 3 moves, the
    /// optimum is 2 (m3 goes up, m6 goes down).
    #[test]
    fn counterexample_needs_exactly_two_moves() {
        let pairs = [(3, 0), (0, 1), (1, 4), (2, 4), (9, 6), (8, 9), (5, 8), (5, 7), (4, 5)];
        let cs: Vec<Constraint> =
            pairs.iter().map(|&(a, b)| c(a, b, Confidence::Medium, "r")).collect();
        let (r, order) = check_all(10, &[false; 10], &cs);
        assert_eq!(order, ["m3", "m0", "m1", "m2", "m4", "m5", "m7", "m8", "m9", "m6"]);
        let moved: Vec<usize> = r.moved.iter().map(|m| m.item).collect();
        assert_eq!(moved, [3, 6]);
        assert_eq!(r.heuristic_groups, 0);
        assert!(r.dropped_cycle.is_empty() && r.dropped_locked.is_empty());
        // The old heuristic (still the fallback) needs 3.
        let (h, _) = check_with(10, &[false; 10], &cs, &HEURISTIC_ONLY);
        assert_eq!((h.moved.len(), h.heuristic_groups), (3, 1));
    }

    /// Brute-force oracle: for several hundred random small cases the weighted number of moves
    /// equals the exhaustive minimum over all orders that satisfy the kept constraints.
    #[test]
    fn minimal_against_exhaustive_search() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let confs = [Confidence::Low, Confidence::Medium, Confidence::High];
        let (mut nontrivial, mut with_locks, mut dropped, mut heuristic_worse) = (0, 0, 0, 0);
        for seed in 0..800 {
            let n = 1 + rng.below(8);
            let k = rng.below(2 * n + 2);
            let cs: Vec<Constraint> = (0..k)
                .map(|_| c(rng.below(n), rng.below(n), confs[rng.below(3)], "r"))
                .collect();
            let locked: Vec<bool> = (0..n).map(|_| rng.below(4) == 0).collect();
            let (r, _) = check_all(n, &locked, &cs);
            assert_eq!(r.heuristic_groups, 0);
            let kept: Vec<&Constraint> = cs
                .iter()
                .enumerate()
                .filter(|&(ci, k)| {
                    k.above != k.below
                        && !r.dropped_cycle.contains(&ci)
                        && !r.dropped_locked.contains(&ci)
                })
                .map(|(_, k)| k)
                .collect();
            let best = oracle(n, &locked, &kept);
            let got = weighted_moves(n, &locked, &r);
            assert_eq!(got, best, "seed {seed}: n={n} locked={locked:?} cs={:?}", pairs_of(&cs));
            // The oracle is a true lower bound: the old heuristic never beats it.
            let (h, _) = check_with(n, &locked, &cs, &HEURISTIC_ONLY);
            if h.dropped_locked == r.dropped_locked {
                let hc = weighted_moves(n, &locked, &h);
                assert!(hc >= best, "seed {seed}: heuristic {hc} below the oracle {best}");
                heuristic_worse += usize::from(hc > best);
            }
            nontrivial += usize::from(got > 0);
            with_locks += usize::from(got > 0 && locked.iter().any(|&l| l));
            dropped += usize::from(!r.dropped_cycle.is_empty() || !r.dropped_locked.is_empty());
        }
        // The random cases really exercise moves, locks and dropped constraints.
        assert!(
            nontrivial > 300 && with_locks > 100 && dropped > 50,
            "{nontrivial} {with_locks} {dropped}"
        );
        eprintln!("oracle: {nontrivial} cases with moves, heuristic worse in {heuristic_worse}");
    }

    fn pairs_of(cs: &[Constraint]) -> Vec<(usize, usize)> {
        cs.iter().map(|k| (k.above, k.below)).collect()
    }

    /// A full chain (unique topological order, like the LOOT style) takes the shortcut; the
    /// min cut gives the same number of moves.
    #[test]
    fn unique_order_shortcut_matches_min_cut() {
        let mut rng = Rng(7);
        for round in 0..20 {
            let n = 60 + rng.below(140);
            // Target order: the current one with some items displaced.
            let mut target: Vec<usize> = (0..n).collect();
            for _ in 0..rng.below(n / 3 + 1) {
                let from = rng.below(n);
                let it = target.remove(from);
                target.insert(rng.below(n), it);
            }
            let locked: Vec<bool> = (0..n).map(|_| rng.below(25) == 0).collect();
            let cs: Vec<Constraint> =
                target.windows(2).map(|w| c(w[0], w[1], Confidence::Low, "LOOT")).collect();
            let (fast, _) = check_all(n, &locked, &cs);
            let slow_limits = Limits { unique_shortcut: false, ..LIMITS };
            let (slow, _) = check_with(n, &locked, &cs, &slow_limits);
            assert_eq!(fast.dropped_locked, slow.dropped_locked, "round {round}");
            assert_eq!(
                weighted_moves(n, &locked, &fast),
                weighted_moves(n, &locked, &slow),
                "round {round}"
            );
        }
    }

    /// Real-build sized inputs (≈3 700 items, ≈22 000 constraints): a nearly sorted list (the
    /// "fix" style) and a LOOT-like chain with locked items hanging off it (no unique order,
    /// so the min cut really runs).
    #[test]
    fn real_sized_lists_are_fast() {
        let n = 3700;
        let mut rng = Rng(42);
        let mut locked = vec![false; n];
        for _ in 0..74 {
            locked[rng.below(n)] = true;
        }

        // Fix style: masters above their dependents (already satisfied) + a few violations.
        let mut cs: Vec<Constraint> = Vec::new();
        for _ in 0..22_000 {
            let (a, b) = (rng.below(n), rng.below(n));
            if a != b {
                cs.push(c(a.min(b), a.max(b), Confidence::Medium, "master"));
            }
        }
        for _ in 0..5 {
            let a = rng.below(n - 10);
            cs.push(c(a + 1 + rng.below(9), a, Confidence::High, "patch"));
        }
        let t = std::time::Instant::now();
        let (r, _) = check_all(n, &locked, &cs);
        let fix_time = t.elapsed();
        assert_eq!(r.heuristic_groups, 0);
        assert!(r.moved.len() <= 10, "{} moves", r.moved.len());

        // LOOT style: chain over the free items in a target order with 1 000 displaced items,
        // plus master-like constraints (consistent with the target) that also hit locked items.
        let mut target: Vec<usize> = (0..n).collect();
        for _ in 0..1000 {
            let it = target.remove(rng.below(n));
            target.insert(rng.below(n), it);
        }
        let mut rank = vec![0; n];
        for (pos, &it) in target.iter().enumerate() {
            rank[it] = pos;
        }
        let free: Vec<usize> = target.iter().copied().filter(|&i| !locked[i]).collect();
        let mut cs: Vec<Constraint> =
            free.windows(2).map(|w| c(w[0], w[1], Confidence::Low, "LOOT")).collect();
        for _ in 0..18_000 {
            let (a, b) = (rng.below(n), rng.below(n));
            if a != b {
                let (hi, lo) = if rank[a] < rank[b] { (a, b) } else { (b, a) };
                cs.push(c(hi, lo, Confidence::Medium, "master"));
            }
        }
        let t = std::time::Instant::now();
        let (r, _) = check_all(n, &locked, &cs);
        let loot_time = t.elapsed();
        assert_eq!(r.heuristic_groups, 0);
        let h = reorder_with(n, &locked, &cs, &HEURISTIC_ONLY);
        if h.dropped_locked == r.dropped_locked {
            assert!(weighted_moves(n, &locked, &r) <= weighted_moves(n, &locked, &h));
        }
        let loot_moves = (r.moved.len(), h.moved.len());

        // Never sorted: LOOT order unrelated to the current one (≈3.4 million forced pairs),
        // locked items again hanging off the chain.
        let mut target: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            target.swap(i, rng.below(i + 1));
        }
        for (pos, &it) in target.iter().enumerate() {
            rank[it] = pos;
        }
        let free: Vec<usize> = target.iter().copied().filter(|&i| !locked[i]).collect();
        let mut cs: Vec<Constraint> =
            free.windows(2).map(|w| c(w[0], w[1], Confidence::Low, "LOOT")).collect();
        for l in (0..n).filter(|&i| locked[i]) {
            let other = free[rng.below(free.len())];
            let (hi, lo) = if rank[l] < rank[other] { (l, other) } else { (other, l) };
            cs.push(c(hi, lo, Confidence::Medium, "master"));
        }
        let t = std::time::Instant::now();
        let (r, _) = check_all(n, &locked, &cs);
        let scrambled_time = t.elapsed();
        assert_eq!(r.heuristic_groups, 0);
        eprintln!(
            "real-sized: fix {fix_time:?}; loot {loot_time:?}, {} moves (heuristic {}); \
             scrambled {scrambled_time:?}, {} moves",
            loot_moves.0,
            loot_moves.1,
            r.moved.len()
        );
        assert!(fix_time.as_secs_f64() < 5.0, "fix: {fix_time:?}");
        assert!(loot_time.as_secs_f64() < 10.0, "loot: {loot_time:?}");
        assert!(scrambled_time.as_secs_f64() < 20.0, "scrambled: {scrambled_time:?}");
    }

    /// The network with only the cover pairs has the same minimum cuts as the one with every
    /// forced pair, so the whole result is identical.
    #[test]
    fn cover_pairs_give_the_same_result_as_all_pairs() {
        let mut rng = Rng(2024);
        let all_pairs = Limits { cover_only: false, unique_shortcut: false, ..LIMITS };
        let covers = Limits { unique_shortcut: false, ..LIMITS };
        for round in 0..150 {
            let n = 10 + rng.below(110);
            let cs: Vec<Constraint> = (0..n + rng.below(3 * n))
                .map(|_| c(rng.below(n), rng.below(n), Confidence::Medium, "r"))
                .collect();
            let locked: Vec<bool> = (0..n).map(|_| rng.below(10) == 0).collect();
            let (a, _) = check_with(n, &locked, &cs, &covers);
            let (b, _) = check_with(n, &locked, &cs, &all_pairs);
            assert_eq!(a, b, "round {round}");
            assert_eq!(a.heuristic_groups, 0);
        }
    }

    /// Over the limits the old heuristic still gives a valid order.
    #[test]
    fn fallback_over_limits_is_valid() {
        let mut rng = Rng(99);
        for _ in 0..200 {
            let n = 2 + rng.below(30);
            let cs: Vec<Constraint> = (0..rng.below(3 * n))
                .map(|_| c(rng.below(n), rng.below(n), Confidence::Medium, "r"))
                .collect();
            let locked: Vec<bool> = (0..n).map(|_| rng.below(5) == 0).collect();
            let tiny = Limits { pairs: 1, words: 1, unique_shortcut: false, cover_only: true };
            let (h, _) = check_with(n, &locked, &cs, &tiny);
            let (r, _) = check_all(n, &locked, &cs);
            if h.dropped_locked == r.dropped_locked {
                assert!(weighted_moves(n, &locked, &r) <= weighted_moves(n, &locked, &h));
            }
        }
    }
}
