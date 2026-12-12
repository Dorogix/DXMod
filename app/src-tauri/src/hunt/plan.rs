//! The bisection of «Охотник на виновника вылета», without any I/O (persisted in `hunt.json`).
//!
//! **Model.** The crash happens when every mod of an unknown culprit set `S` is enabled (one
//! mod, or two mods that only crash together). A step disables a set `D`: the chosen half of the
//! candidates plus everything that cannot load without them ([`Graph::closure`]: plugins whose
//! masters would be missing, mods whose hard framework needs are gone). The tested candidates of
//! the step are `T = D ∩ pool`; mods pulled in by the closure that are not candidates are
//! disabled but never blamed.
//!
//! **Answers.**
//! - crash although `T` was disabled → `S ∩ T = ∅`: `T` is cleared for good;
//! - no crash → `S ∩ T ≠ ∅`: the pool becomes `T`. The rest of the pool is only *assumed*
//!   innocent (true for a single culprit);
//! - unsure → the same step again; a second unsure in a row tries the other half instead, and so
//!   on alternately.
//!
//! **One candidate left.** If no step ever stopped the crash with exactly that candidate
//! disabled (every answer was «crash»), one confirmation step disables it alone. A «crash»
//! there means the culprit is not among the candidates.
//!
//! **Two mods that only crash together.** Once a member `x` is found and some candidates are
//! only assumed innocent, one more step disables all of those while `x` (and what it needs)
//! stays enabled. A crash proves that `x` alone is enough. No crash means both halves stop the
//! crash: another member is among them, and the search continues there with `x` kept enabled.
//! The result is the minimal set found (at most [`MAX_SET`] mods).

use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

/// Largest culprit set searched for.
pub const MAX_SET: usize = 3;

/// The dependency graph of the enabled mods.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    /// Mod folder names; a mod id is an index here.
    pub mods: Vec<String>,
    /// Resources (plugin names `master:X.esm`, framework ids `fw:papyrusutil`).
    pub resources: Vec<String>,
    /// Resources each mod needs.
    pub requires: Vec<Vec<u32>>,
    /// Mods providing each resource.
    pub providers: Vec<Vec<u32>>,
    /// The resource is also provided by something that is never disabled (the game's Data).
    pub fixed: Vec<bool>,
}

impl Graph {
    /// A graph of `mods` without dependencies.
    pub fn new(mods: Vec<String>) -> Graph {
        let n = mods.len();
        Graph {
            mods,
            requires: vec![Vec::new(); n],
            ..Graph::default()
        }
    }

    /// Id of a resource (added when new).
    pub fn resource(&mut self, name: &str) -> u32 {
        if let Some(i) = self.resources.iter().position(|r| r == name) {
            return i as u32;
        }
        self.resources.push(name.to_string());
        self.providers.push(Vec::new());
        self.fixed.push(false);
        (self.resources.len() - 1) as u32
    }

    /// `m` provides `r`.
    pub fn provide(&mut self, m: u32, r: u32) {
        let p = &mut self.providers[r as usize];
        if !p.contains(&m) {
            p.push(m);
        }
    }

    /// `m` needs `r`.
    pub fn require(&mut self, m: u32, r: u32) {
        let q = &mut self.requires[m as usize];
        if !q.contains(&r) {
            q.push(r);
        }
    }

    /// Everything that must be disabled with `seed` (the seed included): a fixpoint over the
    /// resources whose last provider is gone.
    pub fn closure(&self, seed: &BTreeSet<u32>) -> BTreeSet<u32> {
        let mut provides: Vec<Vec<u32>> = vec![Vec::new(); self.mods.len()];
        for (r, ps) in self.providers.iter().enumerate() {
            for &m in ps {
                provides[m as usize].push(r as u32);
            }
        }
        let mut dependents: Vec<Vec<u32>> = vec![Vec::new(); self.resources.len()];
        for (m, rs) in self.requires.iter().enumerate() {
            for &r in rs {
                dependents[r as usize].push(m as u32);
            }
        }
        let mut left: Vec<usize> = self.providers.iter().map(Vec::len).collect();
        let mut off: BTreeSet<u32> = BTreeSet::new();
        let mut queue: VecDeque<u32> = seed.iter().copied().collect();
        while let Some(m) = queue.pop_front() {
            if !off.insert(m) {
                continue;
            }
            for &r in &provides[m as usize] {
                let r = r as usize;
                left[r] -= 1;
                if left[r] == 0 && !self.fixed[r] {
                    for &d in &dependents[r] {
                        if !off.contains(&d) {
                            queue.push_back(d);
                        }
                    }
                }
            }
        }
        off
    }

    /// Mods that `keep` needs enabled (transitively; every provider of a needed resource is
    /// kept, which is the safe side), `keep` included.
    pub fn needed_by(&self, keep: &BTreeSet<u32>) -> BTreeSet<u32> {
        let mut out: BTreeSet<u32> = BTreeSet::new();
        let mut queue: VecDeque<u32> = keep.iter().copied().collect();
        while let Some(m) = queue.pop_front() {
            if !out.insert(m) {
                continue;
            }
            for &r in &self.requires[m as usize] {
                if self.fixed[r as usize] {
                    continue;
                }
                for &p in &self.providers[r as usize] {
                    queue.push_back(p);
                }
            }
        }
        out
    }
}

/// Where the hunt is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// Narrowing the pool.
    #[default]
    Search,
    /// One candidate left: disable it alone.
    Confirm,
    /// A member found: is it enough alone?
    Sufficiency,
    Done,
}

/// An answer for a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    Crash,
    NoCrash,
    Unsure,
}

/// One planned step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepPlan {
    pub phase: Phase,
    /// Candidates chosen to be disabled.
    pub seed: Vec<u32>,
    /// Candidates disabled in the step (`closure ∩ pool`, or the assumed set).
    pub tested: Vec<u32>,
    /// Everything disabled (the closure).
    pub disabled: Vec<u32>,
    /// The other half after an unsure answer.
    pub other_half: bool,
}

/// The state of the bisection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub phase: Phase,
    /// Candidates still suspected.
    pub pool: Vec<u32>,
    /// Members of the culprit set found so far (kept enabled).
    pub keep: Vec<u32>,
    /// Dropped by «no crash» answers: innocent only for a single culprit.
    pub assumed: Vec<u32>,
    /// Proven innocent (the crash happened while they were disabled).
    pub cleared: Vec<u32>,
    /// A «no crash» answer was seen with exactly the pool disabled.
    pub witness: bool,
    pub current: Option<StepPlan>,
    pub unsure_streak: u32,
    pub culprit: Option<Vec<u32>>,
    /// Every candidate was cleared: the culprit is not among them.
    pub not_found: bool,
    /// The pool cannot be split (every split pulls in the whole pool).
    pub inseparable: bool,
    /// The search stopped at [`MAX_SET`] members without checking that they are enough.
    #[serde(default)]
    pub capped: bool,
    /// The last members could not be checked for being enough alone (no such step possible).
    #[serde(default)]
    pub unchecked: bool,
}

fn set(v: &[u32]) -> BTreeSet<u32> {
    v.iter().copied().collect()
}

fn vec(s: &BTreeSet<u32>) -> Vec<u32> {
    s.iter().copied().collect()
}

/// ⌈log₂ n⌉.
pub fn ceil_log2(n: usize) -> u32 {
    if n <= 1 {
        0
    } else {
        usize::BITS - (n - 1).leading_zeros()
    }
}

impl Plan {
    /// A new hunt over `candidates` (ids of `g`).
    pub fn new(g: &Graph, candidates: &[u32]) -> Plan {
        let mut p = Plan {
            pool: vec(&set(candidates)),
            ..Plan::default()
        };
        p.advance(g);
        p
    }

    /// Launches still expected: ⌈log₂ pool⌉ plus one for the final check, plus one per unsure
    /// answer in a row.
    pub fn steps_left(&self) -> u32 {
        let room = self.unsure_streak.min(3);
        match self.phase {
            Phase::Done => 0,
            Phase::Confirm | Phase::Sufficiency => {
                1 + room + u32::from(self.phase == Phase::Confirm)
            }
            Phase::Search => ceil_log2(self.pool.len()) + 1 + room,
        }
    }

    /// Mods that must stay enabled: the found members and what they need.
    fn protected(&self, g: &Graph) -> BTreeSet<u32> {
        g.needed_by(&set(&self.keep))
    }

    /// A step disabling `seed` (dropping seeds whose closure would hit a protected mod).
    fn step_for(
        &self,
        g: &Graph,
        seed: &BTreeSet<u32>,
        over: &BTreeSet<u32>,
        phase: Phase,
    ) -> Option<StepPlan> {
        let protected = self.protected(g);
        let mut chosen: BTreeSet<u32> = BTreeSet::new();
        for &c in seed {
            if protected.contains(&c) {
                continue;
            }
            let mut trial = chosen.clone();
            trial.insert(c);
            if g.closure(&trial).is_disjoint(&protected) {
                chosen = trial;
            }
        }
        if chosen.is_empty() {
            return None;
        }
        let disabled = g.closure(&chosen);
        let tested: BTreeSet<u32> = disabled.intersection(over).copied().collect();
        Some(StepPlan {
            phase,
            seed: vec(&chosen),
            tested: vec(&tested),
            disabled: vec(&disabled),
            other_half: false,
        })
    }

    /// The search step: about half of the pool after the closure.
    fn split(&self, g: &Graph) -> Option<StepPlan> {
        let pool = set(&self.pool);
        let protected = self.protected(g);
        let target = self.pool.len().div_ceil(2);
        let mut chosen: BTreeSet<u32> = BTreeSet::new();
        let mut tested = 0usize;
        for &c in &self.pool {
            if chosen.contains(&c) || protected.contains(&c) {
                continue;
            }
            let mut trial = chosen.clone();
            trial.insert(c);
            let cl = g.closure(&trial);
            if !cl.is_disjoint(&protected) {
                continue;
            }
            let t = cl.intersection(&pool).count();
            if t < self.pool.len() && (t <= target || tested == 0) {
                chosen = trial;
                tested = t;
            }
            if tested >= target {
                break;
            }
        }
        if chosen.is_empty() {
            return None;
        }
        self.step_for(g, &chosen, &pool, Phase::Search)
    }

    /// Plans the next step after a state change.
    fn advance(&mut self, g: &Graph) {
        self.current = None;
        if self.phase == Phase::Done {
            return;
        }
        if self.pool.is_empty() {
            self.finish(true);
            return;
        }
        if self.pool.len() == 1 {
            if self.witness {
                self.found(g, self.pool[0]);
            } else {
                self.phase = Phase::Confirm;
                let pool = set(&self.pool);
                self.current = self.step_for(g, &pool, &pool, Phase::Confirm);
                if self.current.is_none() {
                    // Cannot be disabled alone (something kept needs it): take it as found.
                    self.found(g, self.pool[0]);
                }
            }
            return;
        }
        self.phase = Phase::Search;
        match self.split(g) {
            Some(s) => self.current = Some(s),
            None => {
                // Every way of disabling part of the pool takes the whole pool with it.
                self.inseparable = true;
                let mut c = self.keep.clone();
                c.extend(self.pool.iter().copied());
                self.culprit = Some(c);
                self.phase = Phase::Done;
            }
        }
    }

    fn finish(&mut self, not_found: bool) {
        self.phase = Phase::Done;
        self.current = None;
        if not_found && self.keep.is_empty() {
            self.not_found = true;
            self.culprit = None;
        } else {
            self.culprit = Some(self.keep.clone());
        }
    }

    /// `x` is a member of the culprit set.
    fn found(&mut self, g: &Graph, x: u32) {
        if !self.keep.contains(&x) {
            self.keep.push(x);
        }
        self.pool.clear();
        self.witness = false;
        let keep = set(&self.keep);
        self.assumed.retain(|m| !keep.contains(m));
        if self.assumed.is_empty() {
            self.finish(false);
            return;
        }
        if self.keep.len() >= MAX_SET {
            self.capped = true;
            self.finish(false);
            return;
        }
        self.phase = Phase::Sufficiency;
        let assumed = set(&self.assumed);
        self.current = self.step_for(g, &assumed, &assumed, Phase::Sufficiency);
        if self.current.is_none() {
            self.unchecked = true;
            self.finish(false);
        }
    }

    /// Applies the user's answer for the current step.
    pub fn answer(&mut self, g: &Graph, a: Answer) {
        let Some(step) = self.current.clone() else {
            return;
        };
        if a == Answer::Unsure {
            self.unsure_streak += 1;
            if self.unsure_streak.is_multiple_of(2) && step.phase == Phase::Search {
                // Try the other half.
                let pool = set(&self.pool);
                let rest: BTreeSet<u32> = pool.difference(&set(&step.tested)).copied().collect();
                if let Some(mut s) = self.step_for(g, &rest, &pool, Phase::Search)
                    && s.tested.len() < self.pool.len()
                {
                    s.other_half = !step.other_half;
                    self.current = Some(s);
                }
            }
            return;
        }
        self.unsure_streak = 0;
        let tested = set(&step.tested);
        match (step.phase, a) {
            (Phase::Search | Phase::Confirm, Answer::Crash) => {
                self.cleared.extend(tested.iter().copied());
                self.pool.retain(|m| !tested.contains(m));
            }
            (Phase::Search | Phase::Confirm, Answer::NoCrash) => {
                let rest: Vec<u32> = self
                    .pool
                    .iter()
                    .copied()
                    .filter(|m| !tested.contains(m))
                    .collect();
                self.assumed.extend(rest);
                self.pool = vec(&tested);
                self.witness = true;
            }
            (Phase::Sufficiency, Answer::Crash) => {
                // The members found are enough: everything assumed is innocent.
                self.cleared.extend(tested.iter().copied());
                self.assumed.retain(|m| !tested.contains(m));
                self.finish(false);
                return;
            }
            (Phase::Sufficiency, Answer::NoCrash) => {
                // Both halves stop the crash: another member is among the tested ones.
                self.assumed.retain(|m| !tested.contains(m));
                self.pool = vec(&tested);
                self.witness = true;
                self.phase = Phase::Search;
            }
            _ => {}
        }
        self.cleared.sort_unstable();
        self.cleared.dedup();
        self.assumed.sort_unstable();
        self.assumed.dedup();
        self.advance(g);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(n: usize) -> Graph {
        Graph::new((0..n).map(|i| format!("Mod {i:02}")).collect())
    }

    /// Runs a hunt against an oracle (crash iff every culprit is enabled); `unsure_at` = step
    /// numbers answered «unsure» once. Returns (plan, launches).
    fn run(g: &Graph, candidates: &[u32], culprit: &[u32], unsure_at: &[usize]) -> (Plan, usize) {
        let mut p = Plan::new(g, candidates);
        let mut launches = 0;
        let mut unsure_left: Vec<usize> = unsure_at.to_vec();
        while let Some(step) = p.current.clone() {
            launches += 1;
            assert!(launches < 60, "runaway: {p:?}");
            // The closure keeps the game loadable: every enabled mod has its resources.
            let off = set(&step.disabled);
            for m in 0..g.mods.len() as u32 {
                if off.contains(&m) {
                    continue;
                }
                for &r in &g.requires[m as usize] {
                    let ok = g.fixed[r as usize]
                        || g.providers[r as usize].iter().any(|q| !off.contains(q));
                    assert!(
                        ok,
                        "step {launches}: {} lost {}",
                        g.mods[m as usize], g.resources[r as usize]
                    );
                }
            }
            if let Some(i) = unsure_left.iter().position(|&s| s == launches) {
                unsure_left.remove(i);
                p.answer(g, Answer::Unsure);
                continue;
            }
            let crash = culprit.iter().all(|c| !off.contains(c));
            p.answer(
                g,
                if crash {
                    Answer::Crash
                } else {
                    Answer::NoCrash
                },
            );
        }
        (p, launches)
    }

    #[test]
    fn single_culprit_among_40_in_log_steps() {
        let g = graph(40);
        let all: Vec<u32> = (0..40).collect();
        for culprit in [0u32, 7, 21, 39] {
            let (p, launches) = run(&g, &all, &[culprit], &[]);
            assert_eq!(p.culprit, Some(vec![culprit]), "{p:?}");
            assert!(!p.not_found);
            // ⌈log₂ 40⌉ = 6 halvings, plus the check that it is enough alone (or a confirmation).
            assert!(launches <= 7, "culprit {culprit}: {launches} launches");
        }
        assert_eq!(Plan::new(&g, &all).steps_left(), 7);
        assert_eq!(ceil_log2(100), 7);
    }

    #[test]
    fn unsure_answers_repeat_then_swap_halves() {
        let g = graph(16);
        let all: Vec<u32> = (0..16).collect();
        let (p, launches) = run(&g, &all, &[11], &[1, 2, 5]);
        assert_eq!(p.culprit, Some(vec![11]));
        assert!(launches <= 4 + 1 + 3, "{launches}");
        // A second unsure in a row offers the other half.
        let mut p = Plan::new(&g, &all);
        let first = p.current.clone().unwrap();
        p.answer(&g, Answer::Unsure);
        assert_eq!(
            p.current.as_ref().unwrap().tested,
            first.tested,
            "repeat once"
        );
        p.answer(&g, Answer::Unsure);
        let other = p.current.clone().unwrap();
        assert!(other.other_half);
        assert!(set(&other.tested).is_disjoint(&set(&first.tested)));
        assert_eq!(p.steps_left(), 4 + 1 + 2);
    }

    #[test]
    fn pair_that_only_crashes_together() {
        let g = graph(40);
        let all: Vec<u32> = (0..40).collect();
        for pair in [[3u32, 30], [0, 1], [18, 22], [5, 39]] {
            let (p, launches) = run(&g, &all, &pair, &[]);
            let mut got = p.culprit.clone().unwrap();
            got.sort_unstable();
            assert_eq!(got, pair.to_vec(), "{p:?}");
            assert!(launches <= 15, "{pair:?}: {launches}");
        }
    }

    #[test]
    fn culprit_not_among_candidates() {
        let g = graph(10);
        let (p, launches) = run(&g, &[0, 1, 2, 3], &[8], &[]);
        assert!(p.not_found && p.culprit.is_none(), "{p:?}");
        assert!(launches <= 4, "{launches}");
        assert_eq!(p.cleared, vec![0, 1, 2, 3]);
    }

    #[test]
    fn closure_keeps_masters_and_frameworks_and_does_not_blame_pulled_mods() {
        // 0: Lib.esm (fixed? no) ; 1..5 patches need Lib.esm; 6 a DLL framework; 7, 8 need it;
        // 9: a master the game Data also has (fixed): its dependents are never pulled.
        let mut g = graph(12);
        let lib = g.resource("master:lib.esm");
        g.provide(0, lib);
        for m in 1..=5 {
            g.require(m, lib);
        }
        let fw = g.resource("fw:papyrusutil");
        g.provide(6, fw);
        g.require(7, fw);
        g.require(8, fw);
        let fixed = g.resource("master:dawnguard.esm");
        g.provide(9, fixed);
        g.fixed[fixed as usize] = true;
        g.require(10, fixed);
        // Two providers: only losing both pulls the dependent.
        let two = g.resource("master:shared.esm");
        g.provide(10, two);
        g.provide(11, two);
        g.require(2, two);
        assert_eq!(vec(&g.closure(&set(&[0]))), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(vec(&g.closure(&set(&[6]))), vec![6, 7, 8]);
        assert_eq!(vec(&g.closure(&set(&[9]))), vec![9]);
        assert_eq!(vec(&g.closure(&set(&[10]))), vec![10]);
        assert_eq!(vec(&g.closure(&set(&[10, 11]))), vec![2, 10, 11]);
        assert_eq!(vec(&g.needed_by(&set(&[7]))), vec![6, 7]);
        // The culprit is a patch; its master is a candidate too. Every step stays loadable
        // (checked in `run`) and the master is never blamed.
        let all: Vec<u32> = (0..12).collect();
        let (p, _) = run(&g, &all, &[3], &[]);
        assert_eq!(p.culprit, Some(vec![3]), "{p:?}");
        // Only candidates are tested; a pulled non-candidate is disabled but not blamed.
        let (p, _) = run(&g, &[0, 6, 9], &[0], &[]);
        assert_eq!(p.culprit, Some(vec![0]));
        // A framework used by the culprit stays enabled during the pair check.
        let (p, _) = run(&g, &all, &[7], &[]);
        assert_eq!(p.culprit, Some(vec![7]));
    }

    #[test]
    fn plan_round_trips_through_json() {
        let g = graph(8);
        let p = Plan::new(&g, &[0, 1, 2, 3, 4, 5, 6, 7]);
        let text = serde_json::to_string(&p).unwrap();
        let back: Plan = serde_json::from_str(&text).unwrap();
        assert_eq!(back, p);
        let gt = serde_json::to_string(&g).unwrap();
        assert_eq!(serde_json::from_str::<Graph>(&gt).unwrap(), g);
    }
}
