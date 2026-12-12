//! The mod engine: items, pairwise conflicts, relations (rules 1-4), constraints and moves.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use doryx_core::text::fold_case;
use doryx_core::{ModKind, OriginKind};

use super::ModsContext;
use super::data::{Data, data};
use super::names::{files_count, glob_words, plural, section_display};
use super::patches::{
    KeyIndex, KeyKind, NameInfo, PatchSignal, find_targets, name_info, patch_signal,
};
use crate::order;
use crate::{
    Confidence, Constraint, EngineOutput, ItemKind, Relation, RuleSource, Severity, SortMove,
    SortRule, SortWarning, WarningKind,
};

/// Why one item must be above another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Why {
    /// The lower mod of `about` is a generator output (`generator` = index in
    /// `Data::generators`).
    Output { generator: usize },
    /// The lower mod patches the upper one.
    Patch { kind: KeyKind, signal: PatchSignal },
    /// The lower mod has `plugin` whose master `master` comes from the upper one.
    Master { plugin: String, master: String },
    /// A user or builtin rule.
    Rule { id: String, source: RuleSource, note: Option<String>, relation: Relation },
}

impl Why {
    /// Needs shared files to become a constraint. Only user rules apply unconditionally:
    /// a builtin rule between mods that share no loose file would move mods for nothing.
    fn conflict_driven(&self) -> bool {
        !matches!(self, Why::Rule { source: RuleSource::User, .. })
    }
    /// Tie-break between relations of one pair: rules, outputs, patches, masters.
    fn rank(&self) -> u8 {
        match self {
            Why::Rule { .. } => 0,
            Why::Output { .. } => 1,
            Why::Patch { .. } => 2,
            Why::Master { .. } => 3,
        }
    }
}

/// "`above` must be above `below`" with its cause. `about` = (upper mod, lower mod) the
/// reason talks about; it differs from (`above`, `below`) only for outputs, where a mod is
/// sent above the whole bottom block of outputs (`below` = first item of the block).
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub above: usize,
    pub below: usize,
    pub about: (usize, usize),
    pub confidence: Confidence,
    pub why: Why,
}

impl Rel {
    fn new(above: usize, below: usize, confidence: Confidence, why: Why) -> Rel {
        Rel { above, below, about: (above, below), confidence, why }
    }
}

/// How reasons describe the shared files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Whole-list preview: the current winner is known.
    Preview,
    /// `place_new`: the new mod has no settled position yet.
    New,
}

/// The block of generator outputs at the bottom of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Block {
    /// First item of the block (the separators heading it included).
    pub start: usize,
    /// Last output of the block.
    pub last_output: usize,
}

pub(crate) struct Engine<'a> {
    ctx: &'a ModsContext<'a>,
    data: &'static Data,
    n: usize,
    names: Vec<String>,
    /// Enabled regular mod with a folder: it is in the VFS and takes part in rules 1-3.
    active: Vec<bool>,
    separator: Vec<bool>,
    /// Foreign and backup entries: MO2 decides their priority, they never move.
    fixed: Vec<bool>,
    /// Separator heading each item's section (`None` = before the first separator).
    section: Vec<Option<usize>>,
    /// Generator index of output mods.
    output: Vec<Option<usize>>,
    /// Folded folder name -> item.
    by_name: HashMap<String, usize>,
    /// Conflict-index origin -> item (active mods only).
    origin_item: Vec<Option<usize>>,
    /// (winner, loser) -> number of files where the winner overwrites the loser.
    pairs: HashMap<(usize, usize), u32>,
    infos: Vec<NameInfo>,
    /// Bottom block of outputs in the current order.
    block: Option<Block>,
}

impl<'a> Engine<'a> {
    pub fn new(ctx: &'a ModsContext<'a>) -> Engine<'a> {
        let data = data();
        let mods = &ctx.profile.mods;
        let n = mods.len();
        let names: Vec<String> = mods.iter().map(|m| m.name.clone()).collect();
        let active: Vec<bool> = mods
            .iter()
            .map(|m| m.enabled && m.kind == ModKind::Regular && m.path.is_some())
            .collect();
        let separator: Vec<bool> = mods.iter().map(|m| m.is_separator).collect();
        let fixed: Vec<bool> =
            mods.iter().map(|m| matches!(m.kind, ModKind::Foreign | ModKind::Backup)).collect();
        let mut section = Vec::with_capacity(n);
        let mut cur = None;
        for (i, m) in mods.iter().enumerate() {
            if m.is_separator {
                cur = Some(i);
            }
            section.push(cur);
        }
        let mut by_name = HashMap::with_capacity(n);
        for (i, m) in mods.iter().enumerate() {
            by_name.entry(fold_case(&m.name).into_owned()).or_insert(i);
        }

        let origin_item: Vec<Option<usize>> = ctx
            .conflicts
            .origins()
            .iter()
            .map(|o| {
                if o.kind != OriginKind::Mod {
                    return None;
                }
                o.mod_priority
                    .map(|p| p as usize)
                    .filter(|&p| p < n && mods[p].name == o.name)
                    .or_else(|| by_name.get(fold_case(&o.name).as_ref()).copied())
                    .filter(|&i| active[i])
            })
            .collect();
        let mut pairs: HashMap<(usize, usize), u32> = HashMap::new();
        ctx.conflicts.for_each_conflict(|p| {
            let Some((&w, losers)) = p.split_last() else {
                return;
            };
            let Some(wi) = origin_item.get(w as usize).copied().flatten() else {
                return;
            };
            for &l in losers {
                if let Some(li) = origin_item.get(l as usize).copied().flatten()
                    && li != wi
                {
                    *pairs.entry((wi, li)).or_default() += 1;
                }
            }
        });

        let infos: Vec<NameInfo> = names.iter().map(|nm| name_info(nm, data)).collect();
        let mut e = Engine {
            ctx,
            data,
            n,
            names,
            active,
            separator,
            fixed,
            section,
            output: vec![None; n],
            by_name,
            origin_item,
            pairs,
            infos,
            block: None,
        };
        e.detect_outputs();
        e.block = e.bottom_block(&vec![false; n]);
        e
    }

    /// Rule 1 detection: name patterns, then file signatures.
    fn detect_outputs(&mut self) {
        let excluded = |e: &Self, i: usize| {
            e.data.not_outputs.iter().any(|g| glob_words(g, &e.infos[i].plain))
        };
        for i in 0..self.n {
            if !self.active[i] || excluded(self, i) {
                continue;
            }
            let plain = &self.infos[i].plain;
            self.output[i] = self
                .data
                .generators
                .iter()
                .position(|g| g.names.iter().any(|p| glob_words(p, plain)));
        }
        for (gi, g) in self.data.generators.iter().enumerate() {
            for f in &g.files {
                let Some(fp) = self.ctx.conflicts.who_provides(f) else {
                    continue;
                };
                for o in fp.losers.iter().chain(std::iter::once(&fp.winner)) {
                    if let Some(i) = self.origin_item.get(*o as usize).copied().flatten()
                        && self.output[i].is_none()
                        && !excluded(self, i)
                    {
                        self.output[i] = Some(gi);
                    }
                }
            }
        }
    }

    /// The block of outputs at the bottom: walking up from the last output, the next
    /// output joins while at most `gap` normal mods separate them; the separators right
    /// above the block belong to it. `skip` items (new mods) are ignored.
    fn bottom_block(&self, skip: &[bool]) -> Option<Block> {
        let outs: Vec<usize> = (0..self.n)
            .filter(|&i| !skip[i] && self.active[i] && self.output[i].is_some())
            .collect();
        let &last = outs.last()?;
        let gap = (self.n / 20).max(40);
        let mut low = last;
        for &o in outs.iter().rev().skip(1) {
            let between = (o + 1..low)
                .filter(|&i| self.active[i] && self.output[i].is_none() && !skip[i])
                .count();
            if between > gap {
                break;
            }
            low = o;
        }
        let mut start = low;
        while start > 0 && self.separator[start - 1] && !skip[start - 1] {
            start -= 1;
        }
        Some(Block { start, last_output: last })
    }

    /// First item of the bottom block of outputs (see [`Self::bottom_block`]).
    pub fn block_start(&self) -> Option<usize> {
        self.block.map(|b| b.start)
    }

    fn count(&self, winner: usize, loser: usize) -> u32 {
        self.pairs.get(&(winner, loser)).copied().unwrap_or(0)
    }

    /// Files the two mods share where one of them wins.
    fn shared(&self, a: usize, b: usize) -> u32 {
        self.count(a, b) + self.count(b, a)
    }

    fn label(&self, i: usize) -> String {
        if self.separator[i] {
            section_display(&self.names[i])
        } else {
            self.names[i].clone()
        }
    }

    // ---------------------------------------------------------------------------------------
    // Relations

    /// Rules 1-3: candidate relations between active mods that share files.
    pub fn conflict_relations(&self) -> Vec<Rel> {
        let mut rels = Vec::new();
        self.output_relations(&mut rels);
        self.patch_relations(&mut rels);
        self.master_relations(&mut rels);
        rels
    }

    /// Rule 1. Only outputs of the bottom block count: an output the list keeps in the
    /// middle (with many mods after it) is placed there on purpose. A mod that overwrites
    /// an output is reported only when it sits after the last output (where new installs
    /// land), not inside the block (curated fixes), and when its name does not mark it as a
    /// deliberate override (fix/patch; LOD and map mods over LOD outputs).
    fn output_relations(&self, rels: &mut Vec<Rel>) {
        let Some(block) = self.block else {
            return;
        };
        let mut pairs: Vec<(usize, usize)> = self.pairs.keys().copied().collect();
        pairs.sort_unstable();
        for (w, l) in pairs {
            match (self.output[w], self.output[l]) {
                // A normal mod `w` wins files of output `l`.
                (None, Some(g)) => {
                    if l < block.start || w < block.last_output || self.may_override(w, g) {
                        continue;
                    }
                    rels.push(Rel {
                        above: w,
                        below: block.start,
                        about: (w, l),
                        confidence: Confidence::High,
                        why: Why::Output { generator: g },
                    });
                }
                // Output `w` wins files of normal mod `l`: keep it that way.
                (Some(g), None) if w >= block.start => {
                    rels.push(Rel::new(l, w, Confidence::High, Why::Output { generator: g }));
                }
                _ => {}
            }
        }
    }

    /// The mod's name says it overrides generator `g`'s output on purpose.
    fn may_override(&self, i: usize, g: usize) -> bool {
        let plain = &self.infos[i].plain;
        self.data.output_overrides.iter().any(|p| glob_words(p, plain))
            || self.data.generators[g].allow_after.iter().any(|p| glob_words(p, plain))
    }

    /// Rule 2: patches below their targets.
    fn patch_relations(&self, rels: &mut Vec<Rel>) {
        let signals: Vec<Option<PatchSignal>> =
            self.infos.iter().map(|n| patch_signal(n, self.data)).collect();
        let is_patch: Vec<bool> = signals.iter().map(Option::is_some).collect();
        let indexed: Vec<bool> =
            (0..self.n).map(|i| self.active[i] && self.output[i].is_none()).collect();
        let index = KeyIndex::build(&self.infos, &indexed, self.data);
        for p in 0..self.n {
            let Some(signal) = signals[p].filter(|_| indexed[p]) else {
                continue;
            };
            for t in find_targets(p, &self.infos[p], signal, &self.infos, &is_patch, &index, self.data)
            {
                if !indexed[t.item] {
                    continue;
                }
                let exact = t.kind.exact() && t.signal == PatchSignal::Word;
                rels.push(Rel::new(
                    t.item,
                    p,
                    if exact { Confidence::High } else { Confidence::Medium },
                    Why::Patch { kind: t.kind, signal: t.signal },
                ));
            }
        }
    }

    /// Rule 3: a mod whose active plugin needs a master from another mod is below it.
    /// A plugin's owner is the only normal (non-output) mod that provides the file: when
    /// several do (an update, a translation, a replacer of the plugin), "who provides it"
    /// says nothing about which mod depends on which, so such plugins are skipped.
    /// Outputs that copy plugins (ESLifier) do not count as providers.
    fn master_relations(&self, rels: &mut Vec<Rel>) {
        let Some(pl) = self.ctx.plugins else {
            return;
        };
        let mut owners: HashMap<String, Option<usize>> = HashMap::new();
        let mut owner = |name: &str| -> Option<usize> {
            *owners.entry(fold_case(name).into_owned()).or_insert_with(|| {
                let fp = self.ctx.conflicts.who_provides(name)?;
                let mut found = None;
                for o in fp.losers.iter().chain(std::iter::once(&fp.winner)) {
                    let Some(i) = self.origin_item.get(*o as usize).copied().flatten() else {
                        if self.ctx.conflicts.origins().get(*o as usize).is_some_and(|x| {
                            x.kind != OriginKind::Mod
                        }) {
                            return None; // also in the game Data or overwrite
                        }
                        continue;
                    };
                    if self.output[i].is_some() {
                        continue;
                    }
                    if found.is_some_and(|f| f != i) {
                        return None;
                    }
                    found = Some(i);
                }
                found
            })
        };
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        for e in pl.plugins.iter().filter(|e| e.active) {
            let Some(a) = owner(&e.name) else {
                continue;
            };
            for m in &e.masters {
                let Some(b) = owner(m) else {
                    continue;
                };
                if b == a || !seen.insert((b, a)) {
                    continue;
                }
                rels.push(Rel::new(
                    b,
                    a,
                    Confidence::Medium,
                    Why::Master { plugin: e.name.clone(), master: m.clone() },
                ));
            }
        }
    }

    /// Rule 4: user rules (by folder name, any mod or separator) and builtin rules (by
    /// normalised name, active mods only). Missing user-rule mods become Info warnings.
    pub fn rule_relations(&self, warnings: &mut Vec<SortWarning>) -> Vec<Rel> {
        let mut rels = Vec::new();
        for r in self.ctx.rules.iter().filter(|r| r.kind == ItemKind::Mod) {
            let s = self.by_name.get(fold_case(r.subject.trim()).as_ref()).copied();
            let t = self.by_name.get(fold_case(r.target.trim()).as_ref()).copied();
            match (s, t) {
                (Some(s), Some(t)) if s != t => rels.push(rule_rel(r, s, t)),
                (Some(_), Some(_)) => {}
                _ => {
                    let missing: Vec<&str> = [(s, &r.subject), (t, &r.target)]
                        .iter()
                        .filter(|(i, _)| i.is_none())
                        .map(|(_, n)| n.as_str())
                        .collect();
                    warnings.push(SortWarning {
                        kind: WarningKind::Other,
                        severity: Severity::Info,
                        text: format!(
                            "Правило «{}» {} «{}» не применено: {} нет в списке ({})",
                            r.subject,
                            relation_word(r.relation),
                            r.target,
                            plural(missing.len(), "мода", "модов", "модов"),
                            missing.iter().map(|m| format!("«{m}»")).collect::<Vec<_>>().join(", ")
                        ),
                        names: missing.iter().map(|m| (*m).to_owned()).collect(),
                    });
                }
            }
        }
        let by_key = |name: &str| -> Vec<usize> {
            let key = name_info(name, self.data).key;
            (0..self.n).filter(|&i| self.active[i] && self.infos[i].key == key).collect()
        };
        for r in &self.data.builtin_rules {
            for s in by_key(&r.subject) {
                for t in by_key(&r.target) {
                    if s != t {
                        rels.push(rule_rel(r, s, t));
                    }
                }
            }
        }
        rels
    }

    // ---------------------------------------------------------------------------------------
    // Constraints

    /// Turns relations into constraints for `reorder`, one per pair (the strongest).
    fn constraints(&self, rels: &[Rel], mode: Mode) -> Vec<Constraint> {
        let strength = |r: &Rel| {
            (r.confidence, Reverse(r.why.rank()), self.shared(r.about.0, r.about.1))
        };
        let mut best: HashMap<(usize, usize), usize> = HashMap::new();
        for (k, r) in rels.iter().enumerate() {
            if r.above == r.below {
                continue;
            }
            if r.why.conflict_driven() && self.shared(r.about.0, r.about.1) == 0 {
                continue;
            }
            match best.get(&(r.above, r.below)) {
                Some(&j) if strength(&rels[j]) >= strength(r) => {}
                _ => {
                    best.insert((r.above, r.below), k);
                }
            }
        }
        let mut chosen: Vec<usize> = best.into_values().collect();
        // Order decides cycle breaking among equal confidence (first wins): user and
        // builtin rules, then relations the current order already satisfies, then the
        // violated ones.
        chosen.sort_by_key(|&k| {
            let r = &rels[k];
            let class = match (&r.why, r.above < r.below) {
                (Why::Rule { .. }, _) => 0,
                (_, true) => 1,
                (_, false) => 2,
            };
            (class, r.above, r.below)
        });
        chosen
            .into_iter()
            .map(|k| {
                let r = &rels[k];
                Constraint {
                    above: r.above,
                    below: r.below,
                    confidence: r.confidence,
                    reason: self.reason(r, mode),
                    related: vec![self.label(r.about.0), self.label(r.about.1)],
                    rule_id: match &r.why {
                        Why::Rule { id, .. } => Some(id.clone()),
                        _ => None,
                    },
                }
            })
            .collect()
    }

    fn reason(&self, r: &Rel, mode: Mode) -> String {
        let (ua, lb) = r.about;
        let a = self.label(ua);
        let b = self.label(lb);
        // `v`: files the upper mod currently wins (the relation is violated); otherwise
        // the lower mod already wins `s` files of the upper one.
        let v = self.count(ua, lb) as usize;
        let s = self.count(lb, ua) as usize;
        let files = match mode {
            Mode::New => format!(
                "у них {} {}",
                v + s,
                plural(v + s, "общий файл", "общих файла", "общих файлов")
            ),
            Mode::Preview if v > 0 => format!("сейчас «{a}» перекрывает {v} {}", its_files(v)),
            Mode::Preview => format!("он уже перекрывает {} «{a}»", files_count(s)),
        };
        match &r.why {
            Why::Output { generator } => {
                let g = &self.data.generators[*generator];
                let what = if g.title.is_empty() {
                    "Вывод генератора".to_owned()
                } else {
                    format!("Вывод генератора {}", g.title)
                };
                let tail = if r.below != lb && v > 0 {
                    format!("; «{a}» встаёт над блоком выводов")
                } else {
                    String::new()
                };
                format!("{what} «{b}» должен перекрывать «{a}»: {files}{tail}")
            }
            Why::Patch { kind, signal } => {
                if kind.exact() && *signal == PatchSignal::Word {
                    format!("Патч «{b}» должен стоять ниже «{a}»: {files}")
                } else {
                    format!("Похоже, «{b}» — патч для «{a}», поэтому он должен стоять ниже: {files}")
                }
            }
            Why::Master { plugin, master } => format!(
                "Плагин «{plugin}» из «{b}» требует мастер «{master}» из «{a}», поэтому «{b}» должен стоять ниже: {files}"
            ),
            Why::Rule { source, note, relation, .. } => {
                let who = match source {
                    RuleSource::User => "Правило пользователя",
                    RuleSource::Builtin => "Встроенное правило",
                };
                // Phrased the way the rule was written.
                let text = match relation {
                    Relation::Below => format!("{who}: «{b}» ниже «{a}»"),
                    Relation::Above => format!("{who}: «{a}» выше «{b}»"),
                };
                match note.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                    Some(n) => format!("{text} ({n})"),
                    None => text,
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Locks

    /// User locks: locked names, and whole sections of locked separators.
    fn user_locks(&self) -> Vec<bool> {
        let set: HashSet<String> =
            self.ctx.locked.iter().map(|n| fold_case(n.trim()).into_owned()).collect();
        let mut out = vec![false; self.n];
        let mut section_locked = false;
        for i in 0..self.n {
            let own = set.contains(fold_case(&self.names[i]).as_ref());
            if self.separator[i] {
                section_locked = own;
            }
            out[i] = own || section_locked;
        }
        out
    }

    // ---------------------------------------------------------------------------------------
    // Preview

    pub fn preview(&self) -> EngineOutput {
        let mut warnings = Vec::new();
        let mut rels = self.rule_relations(&mut warnings);
        rels.extend(self.conflict_relations());
        let cs = self.constraints(&rels, Mode::Preview);
        let mut touched = vec![false; self.n];
        for c in &cs {
            touched[c.above] = true;
            touched[c.below] = true;
        }
        let user = self.user_locks();
        // Frozen: user locks, MO2-managed entries, items no constraint touches (every move
        // then has a rule behind it) and the head of the output block (mods that overwrite
        // outputs move above the block, the block itself stays).
        let block_start = self.block.map(|b| b.start);
        let locked: Vec<bool> = (0..self.n)
            .map(|i| user[i] || self.fixed[i] || !touched[i] || Some(i) == block_start)
            .collect();
        let r = order::reorder(self.n, &locked, &cs);
        let mut moves = order::to_moves(ItemKind::Mod, &self.names, &r, &cs);
        self.add_sections(&mut moves, &r.order);
        warnings.extend(order::warnings(&self.names, &r, &cs));
        EngineOutput { moves, warnings, rules_used: cs.len() }
    }

    /// Finishes moves: `related` keeps only the other names, and «(из раздела «X» в «Y»)»
    /// is appended when a move crosses separators.
    fn add_sections(&self, moves: &mut [SortMove], new_order: &[usize]) {
        for m in moves.iter_mut() {
            let own = self.label(m.from_index);
            m.related.retain(|r| *r != own);
        }
        let mut new_section: Vec<Option<usize>> = vec![None; self.n];
        let mut cur = None;
        for &item in new_order {
            new_section[item] = cur;
            if self.separator[item] {
                cur = Some(item);
            }
        }
        for m in moves.iter_mut() {
            let i = m.from_index;
            if self.separator[i] {
                continue;
            }
            let name = |s: usize| section_display(&self.names[s]);
            let suffix = match (self.section[i], new_section[i]) {
                (from, to) if from == to => continue,
                (Some(f), Some(t)) => format!(" (из раздела «{}» в «{}»)", name(f), name(t)),
                (None, Some(t)) => format!(" (в раздел «{}»)", name(t)),
                (Some(f), None) => format!(" (из раздела «{}», вне разделов)", name(f)),
                (None, None) => continue,
            };
            m.reason.push_str(&suffix);
        }
    }

    // ---------------------------------------------------------------------------------------
    // Auto mode

    /// Auto mode (see [`super::place_new`]). Separators are never placed automatically.
    pub fn place_new(&self, new_mods: &[String]) -> EngineOutput {
        self.place_new_from(new_mods, false)
    }

    /// Like [`Self::place_new`], but each new mod starts where it is now (see
    /// [`super::place_new_in_place`]) instead of above the output block.
    pub fn place_new_in_place(&self, new_mods: &[String]) -> EngineOutput {
        self.place_new_from(new_mods, true)
    }

    fn place_new_from(&self, new_mods: &[String], in_place: bool) -> EngineOutput {
        let mut is_new = vec![false; self.n];
        for name in new_mods {
            if let Some(&i) = self.by_name.get(fold_case(name.trim()).as_ref())
                && !self.fixed[i]
                && !self.separator[i]
            {
                is_new[i] = true;
            }
        }
        let user = self.user_locks();
        for i in 0..self.n {
            if user[i] {
                is_new[i] = false; // a locked mod never moves, new or not
            }
        }
        if !is_new.iter().any(|&b| b) {
            return EngineOutput::default();
        }

        // Base list: every other item, in the current order.
        let base: Vec<usize> = (0..self.n).filter(|&i| !is_new[i]).collect();
        let mut bpos = vec![usize::MAX; self.n];
        for (k, &i) in base.iter().enumerate() {
            bpos[i] = k;
        }
        // Slot: right above the bottom block of outputs (or the end). New mods are
        // inserted after base position `slot_after` (None = very top).
        let slot = self.bottom_block(&is_new).map_or(self.n, |b| b.start);
        let slot_after: Option<usize> = base.iter().rposition(|&i| i < slot);

        // High-confidence relations that involve a new mod.
        let mut warnings = Vec::new();
        let mut rels = self.rule_relations(&mut warnings);
        rels.extend(self.conflict_relations());
        rels.retain(|r| r.confidence == Confidence::High && (is_new[r.above] || is_new[r.below]));
        // Output relations aim at the current block head; for new mods the slot is that.
        rels.retain(|r| !(matches!(r.why, Why::Output { .. }) && r.below != r.about.1));
        let cs = self.constraints(&rels, Mode::New);

        let news: Vec<usize> = (0..self.n).filter(|&i| is_new[i]).collect();
        let topo = topo_new(&news, &cs, &is_new);

        // Place each new mod: anchor = base position it goes after, clamped by its
        // constraints against the base and the new mods placed before it.
        let mut anchor: HashMap<usize, Option<usize>> = HashMap::new();
        let mut cause: HashMap<usize, Option<usize>> = HashMap::new();
        for &item in &topo {
            let mut lo: Option<(Option<usize>, usize)> = None; // (min anchor, constraint)
            let mut hi: Option<(Option<usize>, usize)> = None; // (max anchor, constraint)
            for (ci, c) in cs.iter().enumerate() {
                if c.below == item {
                    let need = if is_new[c.above] {
                        match anchor.get(&c.above) {
                            Some(&a) => a,
                            None => continue, // part of a cycle among new mods
                        }
                    } else {
                        Some(bpos[c.above])
                    };
                    if lo.is_none_or(|(a, _)| opt_gt(need, a)) {
                        lo = Some((need, ci));
                    }
                } else if c.above == item && !is_new[c.below] {
                    let limit = bpos[c.below].checked_sub(1);
                    if hi.is_none_or(|(a, _)| opt_gt(a, limit)) {
                        hi = Some((limit, ci));
                    }
                }
            }
            // Contradicting bounds: keep the stronger constraint (ties: the lower bound,
            // i.e. «patch below its target») and report the other one.
            if let (Some((l, lci)), Some((h, hci))) = (lo, hi)
                && opt_gt(l, h)
            {
                if cs[lci].confidence >= cs[hci].confidence {
                    warnings.push(conflict_warning(&self.names, &cs[hci]));
                    hi = None;
                } else {
                    warnings.push(conflict_warning(&self.names, &cs[lci]));
                    lo = None;
                }
            }
            // A new generator output goes to the very bottom (it must win everything);
            // any other new mod goes to the slot above the output block.
            // In place: after the old item right above it now.
            let mut chosen = if self.output[item].is_some() {
                base.len().checked_sub(1)
            } else if in_place {
                base.iter().rposition(|&b| b < item)
            } else {
                slot_after
            };
            let mut why = None;
            if let Some((l, ci)) = lo
                && opt_gt(l, chosen)
            {
                chosen = l;
                why = Some(ci);
            }
            if let Some((h, ci)) = hi
                && opt_gt(chosen, h)
            {
                chosen = h;
                why = Some(ci);
            }
            anchor.insert(item, chosen);
            cause.insert(item, why);
        }

        // Final order: the base with the new mods after their anchors (in topo order).
        let mut at_top: Vec<usize> = Vec::new();
        let mut after: Vec<Vec<usize>> = vec![Vec::new(); base.len()];
        for &item in &topo {
            match anchor[&item] {
                None => at_top.push(item),
                Some(a) => after[a].push(item),
            }
        }
        let mut fin: Vec<usize> = at_top;
        for (k, &b) in base.iter().enumerate() {
            fin.push(b);
            fin.extend(&after[k]);
        }
        let stable = stable_items(&fin, &is_new);

        let next_after_slot = base.get(slot_after.map_or(0, |a| a + 1)).copied();
        let mut moves = Vec::new();
        let mut last_stable: Option<usize> = None;
        for (k, &item) in fin.iter().enumerate() {
            if stable[item] {
                last_stable = Some(item);
                continue;
            }
            let (reason, confidence, related, rule_id) = match cause[&item] {
                Some(ci) => {
                    let c = &cs[ci];
                    (c.reason.clone(), c.confidence, c.related.clone(), c.rule_id.clone())
                }
                None if self.output[item].is_some() => (
                    format!(
                        "Новый вывод генератора «{}» ставится в самый конец списка, чтобы перекрывать остальные моды",
                        self.names[item]
                    ),
                    Confidence::Medium,
                    Vec::new(),
                    None,
                ),
                None if in_place => (
                    format!("Новый мод «{}» остаётся там, куда его поставили", self.names[item]),
                    Confidence::Medium,
                    Vec::new(),
                    None,
                ),
                None => match next_after_slot.filter(|_| slot < self.n) {
                    Some(nx) => (
                        format!(
                            "Новый мод «{}» ставится в конец списка, над блоком выводов генераторов (перед «{}»)",
                            self.names[item],
                            self.label(nx)
                        ),
                        Confidence::Medium,
                        vec![self.label(nx)],
                        None,
                    ),
                    None => (
                        format!("Новый мод «{}» ставится в конец списка", self.names[item]),
                        Confidence::Medium,
                        Vec::new(),
                        None,
                    ),
                },
            };
            moves.push(SortMove {
                kind: ItemKind::Mod,
                name: self.names[item].clone(),
                from_index: item,
                to_index: k,
                after: last_stable.map(|a| self.names[a].clone()),
                reason,
                confidence,
                related,
                rule_id,
                selected: true,
            });
        }
        self.add_sections(&mut moves, &fin);
        EngineOutput { moves, warnings, rules_used: cs.len() }
    }

    // ---------------------------------------------------------------------------------------
    // Test helpers

    /// Files two items share where one of them wins.
    #[cfg(test)]
    pub fn debug_shared(&self, a: usize, b: usize) -> u32 {
        self.shared(a, b)
    }

    /// Generator id of an item.
    #[cfg(test)]
    pub fn output_of(&self, name: &str) -> Option<&'static str> {
        let i = *self.by_name.get(fold_case(name).as_ref())?;
        self.output[i].map(|g| self.data.generators[g].id.as_str())
    }

    /// The bottom block of outputs.
    #[cfg(test)]
    pub fn debug_block(&self) -> Option<Block> {
        self.block
    }
}

fn rule_rel(r: &SortRule, subject: usize, target: usize) -> Rel {
    let (above, below) = match r.relation {
        Relation::Below => (target, subject),
        Relation::Above => (subject, target),
    };
    Rel::new(
        above,
        below,
        Confidence::High,
        Why::Rule { id: r.id.clone(), source: r.source, note: r.note.clone(), relation: r.relation },
    )
}

fn relation_word(r: Relation) -> &'static str {
    match r {
        Relation::Below => "ниже",
        Relation::Above => "выше",
    }
}

/// «его файл» / «его файла» / «его файлов».
fn its_files(n: usize) -> String {
    format!("его {}", plural(n, "файл", "файла", "файлов"))
}

/// `a > b` for anchors where `None` is the very top (smallest).
fn opt_gt(a: Option<usize>, b: Option<usize>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x > y,
        (Some(_), None) => true,
        _ => false,
    }
}

fn conflict_warning(names: &[String], dropped: &Constraint) -> SortWarning {
    SortWarning {
        kind: WarningKind::Cycle,
        severity: Severity::Warning,
        text: format!(
            "Правила противоречат друг другу, одно не применено: «{}» выше «{}» ({})",
            names[dropped.above], names[dropped.below], dropped.reason
        ),
        names: vec![names[dropped.above].clone(), names[dropped.below].clone()],
    }
}

/// New mods in an order where constraints between them hold (Kahn, current position
/// first). On a cycle among new mods the first remaining one is taken.
fn topo_new(news: &[usize], cs: &[Constraint], is_new: &[bool]) -> Vec<usize> {
    let mut indeg: HashMap<usize, usize> = news.iter().map(|&i| (i, 0)).collect();
    let mut succ: HashMap<usize, Vec<usize>> = HashMap::new();
    for c in cs {
        if is_new[c.above] && is_new[c.below] {
            succ.entry(c.above).or_default().push(c.below);
            *indeg.get_mut(&c.below).expect("new mod") += 1;
        }
    }
    let mut out = Vec::with_capacity(news.len());
    let mut done: HashSet<usize> = HashSet::new();
    while out.len() < news.len() {
        let next = news
            .iter()
            .copied()
            .filter(|i| !done.contains(i))
            .find(|i| indeg[i] == 0)
            .or_else(|| news.iter().copied().find(|i| !done.contains(i)))
            .expect("items left");
        done.insert(next);
        out.push(next);
        for s in succ.get(&next).into_iter().flatten() {
            if let Some(d) = indeg.get_mut(s) {
                *d = d.saturating_sub(1);
            }
        }
    }
    out
}

/// Items of `seq` (a permutation of current positions) that keep their relative order:
/// a maximum-weight increasing subsequence where every old item outweighs all new ones.
fn stable_items(seq: &[usize], is_new: &[bool]) -> Vec<bool> {
    let n = seq.len();
    let big = n as u64 + 1;
    let weight = |v: usize| if is_new[v] { 1 } else { big };
    let mut tree: Vec<(u64, usize)> = vec![(0, usize::MAX); n + 1];
    let mut parent = vec![usize::MAX; n];
    let mut best_end = (0u64, usize::MAX);
    for (k, &v) in seq.iter().enumerate() {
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
    stable
}
