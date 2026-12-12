//! Read-only measurement on the real TrueAE build. Nothing is written to the instance.
//!
//! Run: `cargo test -p doryx-sort --no-default-features --features mods --release
//!       mods::real_build -- --ignored --nocapture`
//! Set `DXMOD_SORT_DUMP=<file>` to also write every move and relation to a text file.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Instant;

use doryx_core::{ConflictIndex, Instance, PluginList};

use super::ModsContext;
use super::engine::{Engine, Why};
use crate::{Confidence, SortMove};

const INSTANCE: &str = r"D:\TrueAE\TRUEAE_V54_EXT";

fn rule_of(m: &SortMove) -> &'static str {
    let r = m.reason.as_str();
    if r.starts_with("Вывод") {
        "1 outputs"
    } else if r.starts_with("Патч") {
        "2 patch (exact)"
    } else if r.starts_with("Похоже") {
        "2 patch (fuzzy)"
    } else if r.starts_with("Плагин") {
        "3 masters"
    } else if r.starts_with("Правило") || r.starts_with("Встроенное") {
        "4 rules"
    } else {
        "other"
    }
}

#[test]
#[ignore = "needs the real instance at D:\\TrueAE\\TRUEAE_V54_EXT"]
fn real_build_preview() {
    let t0 = Instant::now();
    let inst = Instance::open(INSTANCE).unwrap();
    let prof = inst.load_profile(None).unwrap();
    let t_open = t0.elapsed();
    let t1 = Instant::now();
    let index = ConflictIndex::for_profile(&inst, &prof);
    let t_index = t1.elapsed();
    let t2 = Instant::now();
    let plugins = PluginList::load(&inst, &prof, Some(&index));
    let t_plugins = t2.elapsed();

    let ctx = ModsContext {
        instance: &inst,
        profile: &prof,
        conflicts: &index,
        plugins: Some(&plugins),
        locked: &[],
        rules: &[],
    };
    let t3 = Instant::now();
    let out = super::preview(&ctx);
    let t_preview = t3.elapsed();

    let mut report = String::new();
    let _ = writeln!(
        report,
        "profile {} | {} items | open {:?} | conflicts {:?} | plugins {:?} | preview {:?} | total {:?}",
        prof.name,
        prof.mods.len(),
        t_open,
        t_index,
        t_plugins,
        t_preview,
        t0.elapsed()
    );
    let _ = writeln!(report, "constraints used: {}", out.rules_used);

    // Relations and violations by rule (before reorder).
    let e = Engine::new(&ctx);
    let rels = e.conflict_relations();
    let mut by_rule: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for r in &rels {
        let shared = e.debug_shared(r.above, r.below);
        if shared == 0 {
            continue;
        }
        let key = format!(
            "{} {:?}",
            match &r.why {
                Why::Output { .. } => "1 outputs",
                Why::Patch { .. } => "2 patch",
                Why::Master { .. } => "3 masters",
                Why::Rule { .. } => "4 rules",
            },
            r.confidence
        );
        let ent = by_rule.entry(key).or_default();
        ent.0 += 1;
        if r.above > r.below {
            ent.1 += 1;
        }
    }
    let _ = writeln!(report, "\nconflict-backed relations (total, violated now):");
    for (k, (t, v)) in &by_rule {
        let _ = writeln!(report, "  {k}: {t}, {v}");
    }
    if let Some(b) = e.debug_block() {
        let _ = writeln!(
            report,
            "\nbottom output block: starts at {} «{}», last output {} «{}»",
            b.start, prof.mods[b.start].name, b.last_output, prof.mods[b.last_output].name
        );
    }
    let _ = writeln!(report, "\noutputs detected:");
    for m in &prof.mods {
        if let Some(g) = e.output_of(&m.name) {
            let _ = writeln!(report, "  [{g}] {} (enabled {})", m.name, m.enabled);
        }
    }

    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for m in &out.moves {
        *counts.entry((rule_of(m).to_owned(), format!("{:?}", m.confidence))).or_default() += 1;
    }
    let _ = writeln!(report, "\nmoves: {}", out.moves.len());
    for ((r, c), n) in &counts {
        let _ = writeln!(report, "  {r} {c}: {n}");
    }
    let _ = writeln!(report, "\nwarnings: {}", out.warnings.len());
    for w in out.warnings.iter().take(40) {
        let _ = writeln!(report, "  [{:?}/{:?}] {}", w.kind, w.severity, w.text);
    }
    let _ = writeln!(report, "\nsample moves:");
    let step = (out.moves.len() / 30).max(1);
    for m in out.moves.iter().step_by(step).take(30) {
        let _ = writeln!(
            report,
            "  {} -> {} after {:?} [{:?}] {}",
            m.from_index, m.to_index, m.after, m.confidence, m.reason
        );
    }

    // Auto mode, pretending a few existing mods were just installed (nothing is applied).
    for name in [
        "RS Children - Cutting Room Floor patch",
        "Obi's Elven Assassin 4K 3BA",
        "Pandora_Output OSTIM",
    ] {
        let t = Instant::now();
        let placed = super::place_new(&ctx, &[name.to_owned()]);
        let _ = writeln!(report, "\nplace_new «{name}» ({:?}):", t.elapsed());
        for m in &placed.moves {
            let _ = writeln!(
                report,
                "  {} -> {} after {:?} [{:?}] {}",
                m.from_index, m.to_index, m.after, m.confidence, m.reason
            );
        }
        for w in &placed.warnings {
            let _ = writeln!(report, "  warning: {}", w.text);
        }
    }

    // Simulation in memory (the instance is only read): a few mods dragged to the very bottom,
    // as if just installed there. Rule 1 should send them above the output block, rule 2
    // should bring patches of «Lux» back below it.
    let mut sim = prof.clone();
    let dragged = [
        "Lux",
        "Obi's Druchii Armor 4K 3BA",
        "Wine Duchess 3BA SMP 4K",
        "ANIM - Leito's animations for Ostim Standalone",
    ];
    let mut tail = Vec::new();
    sim.mods.retain(|m| {
        if dragged.contains(&m.name.as_str()) {
            tail.push(m.clone());
            false
        } else {
            true
        }
    });
    sim.mods.extend(tail);
    for (i, m) in sim.mods.iter_mut().enumerate() {
        m.priority = i as u32;
    }
    let sim_index = ConflictIndex::for_profile(&inst, &sim);
    let sim_plugins = PluginList::load(&inst, &sim, Some(&sim_index));
    let sim_ctx = ModsContext {
        instance: &inst,
        profile: &sim,
        conflicts: &sim_index,
        plugins: Some(&sim_plugins),
        locked: &[],
        rules: &[],
    };
    let t = Instant::now();
    let sim_out = super::preview(&sim_ctx);
    let _ = writeln!(
        report,
        "\nsimulation (4 mods dragged to the bottom): {} moves, {} warnings, {:?}",
        sim_out.moves.len(),
        sim_out.warnings.len(),
        t.elapsed()
    );
    for m in sim_out.moves.iter().take(30) {
        let _ = writeln!(
            report,
            "  {} -> {} after {:?} [{:?}] {}",
            m.from_index, m.to_index, m.after, m.confidence, m.reason
        );
    }
    for w in sim_out.warnings.iter().take(10) {
        let _ = writeln!(report, "  warning: {}", w.text);
    }
    println!("{report}");

    if let Ok(path) = std::env::var("DXMOD_SORT_DUMP") {
        let mut full = report.clone();
        let _ = writeln!(full, "\nALL MOVES:");
        for m in &out.moves {
            let _ = writeln!(
                full,
                "{} | {} -> {} after {:?} [{:?}] {}",
                m.name, m.from_index, m.to_index, m.after, m.confidence, m.reason
            );
        }
        let _ = writeln!(full, "\nALL WARNINGS:");
        for w in &out.warnings {
            let _ = writeln!(full, "[{:?}] {}", w.kind, w.text);
        }
        let _ = writeln!(full, "\nVIOLATED RELATIONS:");
        for r in &rels {
            let shared = e.debug_shared(r.above, r.below);
            if shared > 0 && r.above > r.below {
                let _ = writeln!(
                    full,
                    "{:?} {:?} | {} ({}) ABOVE {} ({}) | files {}",
                    r.confidence,
                    r.why,
                    prof.mods[r.above].name,
                    r.above,
                    prof.mods[r.below].name,
                    r.below,
                    shared
                );
            }
        }
        let _ = writeln!(full, "\nPATCH RELATIONS (all, with shared files):");
        for r in &rels {
            if matches!(r.why, Why::Patch { .. }) {
                let shared = e.debug_shared(r.above, r.below);
                let _ = writeln!(
                    full,
                    "{:?} {:?} | patch {} -> target {} | files {} | violated {}",
                    r.confidence,
                    r.why,
                    prof.mods[r.below].name,
                    prof.mods[r.above].name,
                    shared,
                    r.above > r.below
                );
            }
        }
        std::fs::write(&path, full).unwrap();
    }

    // Sanity: every move is explained and no move has Low confidence.
    assert!(out.moves.iter().all(|m| m.confidence != Confidence::Low));
}
