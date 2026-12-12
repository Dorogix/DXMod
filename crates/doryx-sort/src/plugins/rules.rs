//! "Fix" style constraints and their Russian explanations.
//!
//! Every reason names both plugins and reads well whichever of the two moves.

use doryx_core::PluginList;

use super::items::{Items, has_plugin_extension};
use super::warning;
pub(crate) use crate::generated::{Gen, classify_generated};
use crate::{Confidence, Constraint, ItemKind, Relation, Severity, SortRule, SortWarning, WarningKind};

pub(crate) fn reason_master(master: &str, dependent: &str) -> String {
    format!("Мастер «{master}» должен грузиться раньше «{dependent}»")
}

pub(crate) fn reason_boundary(master: &str, regular: &str) -> String {
    format!(
        "Игра всегда грузит мастер-файлы раньше обычных плагинов: «{master}» должен стоять выше «{regular}»"
    )
}

pub(crate) fn reason_after(plugin: &str, earlier: &str, user: bool) -> String {
    if user {
        format!("По вашим правилам LOOT (userlist) «{plugin}» грузится после «{earlier}»")
    } else {
        format!("По правилам LOOT «{plugin}» грузится после «{earlier}»")
    }
}

pub(crate) fn reason_req(plugin: &str, required: &str, user: bool) -> String {
    if user {
        format!("По вашим правилам LOOT (userlist) «{plugin}» требует «{required}», поэтому «{required}» грузится раньше")
    } else {
        format!("По правилам LOOT «{plugin}» требует «{required}», поэтому «{required}» грузится раньше")
    }
}

/// Why `earlier` (a generator output or a normal plugin) must load before `later`.
fn pipeline(earlier: Gen, later: Gen) -> Option<&'static str> {
    use Gen::*;
    match (earlier, later) {
        (Patcher | Parallax, DynDolod) => Some("LOD DynDOLOD строят после всех патчей, поверх них"),
        (Patcher | Parallax, Occlusion) => Some("Occlusion строят последним, поверх всех патчей"),
        (DynDolod, Occlusion) => Some("Occlusion.esp строят после DynDOLOD.esp"),
        _ => None,
    }
}

pub(crate) struct Rules<'a> {
    items: &'a Items,
    /// `place_new`: keep only constraints and warnings that touch these items.
    focus: Option<&'a [bool]>,
    pub constraints: Vec<Constraint>,
    pub warnings: Vec<SortWarning>,
}

impl<'a> Rules<'a> {
    pub fn new(items: &'a Items, focus: Option<&'a [bool]>) -> Rules<'a> {
        Rules { items, focus, constraints: Vec::new(), warnings: Vec::new() }
    }

    fn in_focus(&self, i: usize) -> bool {
        self.focus.is_none_or(|f| f[i])
    }

    /// Adds "`above` above `below`". Ignored when it cannot hold in the game: a regular plugin
    /// can never load before a master file (the engine loads masters first).
    pub fn push(
        &mut self,
        above: usize,
        below: usize,
        confidence: Confidence,
        reason: String,
        rule_id: Option<String>,
    ) -> bool {
        let it = self.items;
        if above == below
            || !(self.in_focus(above) || self.in_focus(below))
            || (it.master[below] && !it.master[above])
        {
            return false;
        }
        self.constraints.push(Constraint {
            above,
            below,
            confidence,
            reason,
            related: vec![it.names[above].clone(), it.names[below].clone()],
            rule_id,
        });
        true
    }

    fn warn(&mut self, item: usize, kind: WarningKind, severity: Severity, text: String, names: Vec<String>) {
        if self.in_focus(item) {
            self.warnings.push(warning(kind, severity, text, names));
        }
    }

    /// (a) Every master of an enabled plugin loads before it (High). A regular plugin that is
    /// a master of a master file is hoisted by the game itself, so it gets no constraint.
    pub fn masters(&mut self, list: &PluginList) {
        let it = self.items;
        for (i, p) in list.plugins.iter().enumerate() {
            if !p.active {
                continue;
            }
            for m in &p.masters {
                match it.find(m) {
                    Some(j) if j == i => {}
                    Some(j) if it.active[j] => {
                        let reason = reason_master(&it.names[j], &it.names[i]);
                        self.push(j, i, Confidence::High, reason, None);
                    }
                    Some(j) => self.warn(
                        i,
                        WarningKind::MissingMaster,
                        Severity::Error,
                        format!(
                            "Плагину «{}» нужен мастер «{}», но он выключен — игра вылетит при запуске",
                            it.names[i], it.names[j]
                        ),
                        vec![it.names[i].clone(), it.names[j].clone()],
                    ),
                    None => self.warn(
                        i,
                        WarningKind::MissingMaster,
                        Severity::Error,
                        format!(
                            "Плагину «{}» нужен мастер «{m}», а его нет ни в одном включённом моде",
                            it.names[i]
                        ),
                        vec![it.names[i].clone(), m.clone()],
                    ),
                }
            }
        }
    }

    /// Master files load before regular plugins (High). Encoded per segment between locked
    /// plugins (nothing crosses those) with two anchors instead of all pairs: every master
    /// above the segment's first regular plugin, its last master above every regular plugin.
    /// `engine::solve` re-checks the result and adds pairs if needed.
    pub fn master_boundary(&mut self) {
        let it = self.items;
        let mut segments: Vec<Vec<usize>> = Vec::new();
        for i in it.active_indices().into_iter().filter(|&i| !it.locked[i]) {
            match segments.last_mut() {
                Some(s) if it.seg[s[0]] == it.seg[i] => s.push(i),
                _ => segments.push(vec![i]),
            }
        }
        let mut regular_above: Option<usize> = None;
        for act in segments {
            // A master below a regular plugin of an earlier segment: a wall is in the way.
            if let (Some(g), Some(&m)) = (regular_above, act.iter().find(|&&i| it.master[i])) {
                let w = it.wall_between(g, m).unwrap_or(g);
                self.warn(
                    m,
                    WarningKind::Locked,
                    Severity::Info,
                    format!(
                        "Между «{}» и мастер-файлом «{}» стоит {}, через него плагины не переставляются — {}",
                        it.names[g],
                        it.names[m],
                        it.wall_label(w),
                        reason_boundary(&it.names[m], &it.names[g])
                    ),
                    vec![it.names[g].clone(), it.names[m].clone(), it.names[w].clone()],
                );
            }
            regular_above = regular_above.or_else(|| act.iter().copied().find(|&i| !it.master[i]));
            let (Some(&first_regular), Some(&last_master)) = (
                act.iter().find(|&&i| !it.master[i]),
                act.iter().rev().find(|&&i| it.master[i]),
            ) else {
                continue;
            };
            for &i in &act {
                if it.master[i] {
                    let reason = reason_boundary(&it.names[i], &it.names[first_regular]);
                    self.push(i, first_regular, Confidence::High, reason, None);
                } else {
                    let reason = reason_boundary(&it.names[last_master], &it.names[i]);
                    self.push(last_master, i, Confidence::High, reason, None);
                }
            }
        }
    }

    /// (c) Generator outputs keep the documented pipeline order (Medium).
    pub fn generated(&mut self) {
        let it = self.items;
        let gens: Vec<(usize, Gen)> = it
            .active_indices()
            .into_iter()
            .filter_map(|i| classify_generated(&it.names[i]).map(|g| (i, g)))
            .collect();
        for &(a, ga) in &gens {
            for &(b, gb) in &gens {
                if let Some(why) = pipeline(ga, gb) {
                    let reason = format!(
                        "Вывод генератора «{}» должен грузиться после «{}»: {why}",
                        it.names[b], it.names[a]
                    );
                    self.push(a, b, Confidence::Medium, reason, None);
                }
            }
        }
    }

    /// `place_new` only: a new regular plugin goes above generator outputs, which are rebuilt
    /// after installing mods (Medium).
    pub fn new_above_generated(&mut self, list: &PluginList) {
        let Some(focus) = self.focus else { return };
        let it = self.items;
        let act = it.active_indices();
        let outputs: Vec<usize> = act
            .iter()
            .copied()
            .filter(|&g| !focus[g] && !it.master[g] && classify_generated(&it.names[g]).is_some())
            .collect();
        for &n in act.iter().filter(|&&n| focus[n] && !it.master[n]) {
            if classify_generated(&it.names[n]).is_some() {
                continue;
            }
            // A patch for an output (it has an output as a master) belongs to the generated
            // tail itself: its masters place it.
            let patches_output = list.plugins[n]
                .masters
                .iter()
                .filter_map(|m| it.find(m))
                .any(|m| classify_generated(&it.names[m]).is_some());
            if patches_output {
                continue;
            }
            for &g in &outputs {
                let reason = format!(
                    "Новый плагин «{}» ставится выше результата генератора «{}»: генераторы пересобирают последними",
                    it.names[n], it.names[g]
                );
                self.push(n, g, Confidence::Medium, reason, None);
            }
        }
    }

    /// (d) DXMod user rules for plugins (High). Rules about disabled plugins wait until both
    /// plugins are enabled.
    pub fn user_rules(&mut self, rules: &[SortRule]) {
        let it = self.items;
        for r in rules.iter().filter(|r| r.kind == ItemKind::Plugin) {
            let (Some(s), Some(t)) = (it.find(&r.subject), it.find(&r.target)) else {
                let missing = if it.find(&r.subject).is_none() { &r.subject } else { &r.target };
                if self.focus.is_none() {
                    self.warnings.push(warning(
                        WarningKind::Other,
                        Severity::Info,
                        format!("Правило не применено: плагина «{missing}» нет в списке"),
                        vec![r.subject.clone(), r.target.clone()],
                    ));
                }
                continue;
            };
            if !it.active[s] || !it.active[t] || s == t {
                continue;
            }
            let (above, below, word) = match r.relation {
                Relation::Below => (t, s, "ниже"),
                Relation::Above => (s, t, "выше"),
            };
            let mut reason = format!("Ваше правило: «{}» {word} «{}»", it.names[s], it.names[t]);
            if let Some(note) = r.note.as_deref().filter(|n| !n.trim().is_empty()) {
                reason.push_str(&format!(" ({})", note.trim()));
            }
            if !self.push(above, below, Confidence::High, reason, Some(r.id.clone()))
                && it.master[below]
                && !it.master[above]
                && self.in_focus(s)
            {
                self.warnings.push(warning(
                    WarningKind::Other,
                    Severity::Warning,
                    format!(
                        "Правило «{}» {word} «{}» невыполнимо: игра всегда грузит мастер-файлы раньше обычных плагинов",
                        it.names[s], it.names[t]
                    ),
                    vec![it.names[s].clone(), it.names[t].clone()],
                ));
            }
        }
    }

    /// (b) A LOOT `after`/`req` entry of `plugin` naming `other`, whose conditions held.
    pub fn loot_relation(&mut self, plugin: usize, other: usize, req: bool, user: bool) {
        let it = self.items;
        let (p, o) = (&it.names[plugin], &it.names[other]);
        let (reason, confidence) = match (req, user) {
            (true, _) => (reason_req(p, o, user), Confidence::High),
            (false, true) => (reason_after(p, o, true), Confidence::High),
            (false, false) => (reason_after(p, o, false), Confidence::Medium),
        };
        self.push(other, plugin, confidence, reason, None);
    }

    /// A LOOT requirement that is not installed or not enabled.
    pub fn missing_requirement(&mut self, plugin: usize, required: &str, disabled: bool) {
        if !has_plugin_extension(required) {
            return;
        }
        let it = self.items;
        let state = if disabled { "но он выключен" } else { "а его нет в списке" };
        self.warn(
            plugin,
            WarningKind::Other,
            Severity::Warning,
            format!("По правилам LOOT «{}» требует «{required}», {state}", it.names[plugin]),
            vec![it.names[plugin].clone(), required.to_owned()],
        );
    }
}
