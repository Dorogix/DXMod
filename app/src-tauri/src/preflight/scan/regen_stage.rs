//! «Автоперегенерация»: the scan stage that replaces the old check 10 (`generator-outdated`).
//! From the walk it already made (no second walk) it builds [`RegenSnapshot`]: every input a
//! generator really reads, grouped into units with the winning files' stamps and providers
//! (design note §3.3, §3.5). Files the game writes into mods (SKSE logs, MCM settings) are
//! outside every unit by construction: only the kinds below are collected.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use doryx_core::OriginKind;
use doryx_core::text::fold_case;
use doryx_insight::regen::{self as rg, UnitFile};

use super::{Cand, CheckCtx, Facts, Kind, ScanInput, body_family, file_name};
use crate::regen::snapshot::{
    BodySlideSnap, FileStamp, PandoraOutputCand, PandoraSnap, PluginSnap, RegenSnapshot, SetSnap, SnapOrigin, Unit,
    WorldLite,
};

/// The stage's time budget on top of a warm scan; past it, the remaining non-essential work
/// (hashing BodySlide's shape data) is skipped and the scan says so.
pub(super) const BUDGET_MS: u64 = 150;

/// `info.ini` of a Nemesis patch / `info.xml` of a Pandora patch (read for its name).
pub(super) fn is_info_file(folded: &str) -> bool {
    rg::patch_path(folded).is_some_and(|(e, _, inner)| rg::is_patch_info(e, inner))
}

/// The facts of a BodySlide project.
pub(super) fn osp_facts(data: &[u8]) -> Facts {
    let text = String::from_utf8_lossy(data);
    Facts::Osp {
        sets: rg::parse_osp(&text)
            .into_iter()
            .map(|s| {
                let out = s.output();
                (s.name, out, s.gen_weights, s.data_folders)
            })
            .collect(),
    }
}

/// The facts of an FNIS list, a patch info file, BodySlide groups and presets.
pub(super) fn text_facts(kind: Kind, data: &[u8]) -> Facts {
    let text = String::from_utf8_lossy(data);
    match kind {
        Kind::FnisList => {
            let f = rg::fnis_list_facts(&text);
            Facts::FnisList { animations: f.animations, aa: f.aa_prefix }
        }
        Kind::BsGroup => Facts::BsGroups { groups: rg::parse_slider_groups(&text) },
        Kind::BsPreset => Facts::BsPresets { presets: rg::parse_slider_presets(&text) },
        _ => Facts::Info {
            name: if text.trim_start_matches('\u{feff}').trim_start().starts_with('<') {
                rg::info_xml_name(&text)
            } else {
                rg::info_ini_name(&text)
            },
        },
    }
}

/// A plugin's record facts (never fails: an unreadable plugin keeps `ok: false`).
pub(super) fn world_facts(path: &Path, walk: bool) -> Facts {
    match rg::world_facts_file(path, walk) {
        Ok(w) => Facts::World {
            ok: true,
            top: w.top,
            wrld: w.wrld,
            refr: w.refr,
            land: w.land,
            cell: w.cell,
            worlds: w.worlds,
        },
        Err(_) => Facts::World { ok: false, top: Vec::new(), wrld: false, refr: 0, land: 0, cell: 0, worlds: 0 },
    }
}

/// The provider key of every origin in unit hashes (folded mod name, `data`, `overwrite`).
fn provider_keys(ctx: &CheckCtx) -> Vec<String> {
    ctx.origins
        .iter()
        .map(|o| match o.kind {
            OriginKind::GameData => "data".to_string(),
            OriginKind::Overwrite => "overwrite".to_string(),
            OriginKind::Mod => fold_case(&o.name).into_owned(),
        })
        .collect()
}

fn origin_label(ctx: &CheckCtx, oid: u32) -> String {
    let o = &ctx.origins[oid as usize];
    match o.kind {
        OriginKind::GameData => crate::tools::run::GAME_DATA_NAME.to_string(),
        OriginKind::Overwrite => "overwrite".to_string(),
        OriginKind::Mod => o.name.clone(),
    }
}

/// Accumulates the files of one unit.
#[derive(Default)]
struct Acc<'a> {
    files: Vec<UnitFile<'a>>,
    /// (origin, files) in first-seen order.
    providers: Vec<(u32, usize)>,
    newest: u64,
    newest_mtime: u64,
}

impl<'a> Acc<'a> {
    fn add(&mut self, keys: &'a [String], c: &'a Cand) {
        self.files.push(UnitFile { folded: &c.folded, size: c.size, mtime: c.mtime, provider: &keys[c.origin as usize] });
        match self.providers.iter_mut().find(|p| p.0 == c.origin) {
            Some(p) => p.1 += 1,
            None => self.providers.push((c.origin, 1)),
        }
        self.newest = self.newest.max(c.mtime.max(c.ctime));
        self.newest_mtime = self.newest_mtime.max(c.mtime);
    }

    fn unit(mut self, ctx: &CheckCtx, id: String, label: String, key: String, count: u64, first: Option<u32>) -> Unit {
        // Providers: the one named first (the info file's / the list's mod), then by priority.
        self.providers.sort_by_key(|p| std::cmp::Reverse(p.0));
        if let Some(f) = first
            && let Some(i) = self.providers.iter().position(|p| p.0 == f)
        {
            let p = self.providers.remove(i);
            self.providers.insert(0, p);
        }
        Unit {
            hash: rg::unit_hash(&self.files),
            files: self.files.len(),
            providers: self.providers.iter().map(|p| origin_label(ctx, p.0)).collect(),
            newest: self.newest,
            newest_mtime: self.newest_mtime,
            id,
            label,
            key,
            count,
        }
    }
}

fn stamp(ctx: &CheckCtx, c: &Cand) -> FileStamp {
    FileStamp { path: ctx.physical(c), size: c.size, mtime: c.mtime }
}

/// Builds the snapshot of the current list.
pub(super) fn build(ctx: &CheckCtx, world: &HashMap<(u32, &str), Facts>, input: &ScanInput) -> RegenSnapshot {
    let t0 = std::time::Instant::now();
    let mut snap = RegenSnapshot {
        session: input.session,
        generation: input.generation,
        profile: input.profile_name.clone(),
        instance: input.instance.dir.clone(),
        at_ms: chrono::Utc::now().timestamp_millis(),
        ..RegenSnapshot::default()
    };
    snap.origins = ctx
        .origins
        .iter()
        .zip(ctx.walked)
        .map(|(o, w)| SnapOrigin {
            name: o.name.clone(),
            kind: o.kind,
            path: o.path.clone(),
            created: w.created,
            newest: w.newest,
            files: w.files,
            bytes: w.bytes,
        })
        .collect();
    for (i, o) in ctx.origins.iter().enumerate() {
        if o.kind == OriginKind::Mod {
            snap.by_name.insert(fold_case(&o.name).into_owned(), i as u32);
        }
    }
    let keys = provider_keys(ctx);
    snap.pandora = pandora(ctx, &keys);
    // Pandora is the one rebuilt without a window: always whole. BodySlide's shape data is the
    // part that may be skipped when the budget is gone already.
    let light = t0.elapsed().as_millis() as u64 > BUDGET_MS;
    snap.bodyslide = bodyslide(ctx, &keys, light);
    let mut lod: HashMap<u32, usize> = HashMap::new();
    for c in ctx.winners.iter().filter(|c| c.kind == Kind::LodAsset) {
        *lod.entry(c.origin).or_default() += 1;
    }
    snap.lod_assets = lod.into_iter().collect();
    snap.lod_assets.sort();
    snap.plugins = plugins(ctx, world, input);
    snap.stage_ms = t0.elapsed().as_millis() as u64;
    snap
}

/// Pandora's inputs (§1.3, §3.3).
/// Where a patch's info file is (origin) and the name it gives.
type InfoAt = (u32, Option<String>);

fn pandora<'a>(ctx: &'a CheckCtx, keys: &'a [String]) -> PandoraSnap {
    let mut out = PandoraSnap::default();
    // Patch folders: every winning file under a code, the code counts with its info file.
    let mut codes: HashMap<String, (Acc, Option<InfoAt>)> = HashMap::new();
    for c in ctx.winners.iter().filter(|c| c.kind == Kind::Patch) {
        let Some((engine, code, inner)) = rg::patch_path(&c.folded) else { continue };
        let e = codes.entry(code.to_string()).or_default();
        e.0.add(keys, c);
        if rg::is_patch_info(engine, inner) {
            let name = match ctx.small.get(&(c.origin, c.folded.as_str(), c.kind)) {
                Some(Facts::Info { name }) => name.clone(),
                _ => None,
            };
            e.1 = Some((c.origin, name));
        }
    }
    let mut code_names: Vec<String> = codes.keys().cloned().collect();
    code_names.sort();
    for code in code_names {
        let (acc, info) = codes.remove(&code).unwrap_or_default();
        match info {
            Some((origin, name)) => {
                let label = name.unwrap_or_else(|| code.clone());
                out.patches.push(acc.unit(ctx, format!("patch:{code}"), label, code.clone(), 0, Some(origin)));
            }
            None => {
                let mut mods: Vec<String> = acc.providers.iter().map(|p| origin_label(ctx, p.0)).collect();
                mods.dedup();
                out.no_info.push((code, mods));
            }
        }
    }
    // FNIS lists with their graphs (Pandora's own pairing rule).
    let lists: Vec<&&Cand> = ctx.winners.iter().filter(|c| c.kind == Kind::FnisList).collect();
    let exists: HashMap<&str, &Cand> = ctx
        .winners
        .iter()
        .filter(|c| matches!(c.kind, Kind::FnisList | Kind::FnisGraph))
        .map(|c| (c.folded.as_str(), *c))
        .collect();
    let list_names: Vec<String> = lists.iter().map(|c| c.folded.clone()).collect();
    let (pairs, rejected) = rg::pair_fnis_lists(&list_names, &|p| exists.contains_key(p));
    // Alternate animations: the hkx files of the list's folder (Pandora copies them).
    let aa_dirs: HashSet<String> = pairs
        .iter()
        .filter(|p| {
            exists.get(p.list.as_str()).is_some_and(|c| {
                matches!(ctx.small.get(&(c.origin, c.folded.as_str(), c.kind)), Some(Facts::FnisList { aa: Some(_), .. }))
            })
        })
        .filter_map(|p| p.list.rsplit_once('\\').map(|(d, _)| d.to_string()))
        .collect();
    let mut aa_files: HashMap<&str, Vec<&Cand>> = HashMap::new();
    if !aa_dirs.is_empty() {
        for c in ctx.winners.iter().filter(|c| c.kind == Kind::Hkx) {
            if let Some((d, _)) = c.folded.rsplit_once('\\')
                && let Some(k) = aa_dirs.get(d)
            {
                aa_files.entry(k.as_str()).or_default().push(c);
            }
        }
    }
    for p in &pairs {
        let (Some(list), Some(graph)) = (exists.get(p.list.as_str()), exists.get(p.graph.as_str())) else { continue };
        let mut acc = Acc::default();
        acc.add(keys, list);
        acc.add(keys, graph);
        let animations = match ctx.small.get(&(list.origin, list.folded.as_str(), list.kind)) {
            Some(Facts::FnisList { animations, .. }) => *animations as u64,
            _ => 0,
        };
        if let Some((d, _)) = p.list.rsplit_once('\\')
            && let Some(v) = aa_files.get(d)
        {
            for c in v {
                acc.add(keys, c);
            }
        }
        let label = file_name(&list.rel).trim_end_matches(".txt").trim_end_matches(".TXT").to_string();
        out.fnis.push(acc.unit(ctx, p.id(), label, p.log_name(), animations, Some(list.origin)));
    }
    for r in rejected {
        if let Some(c) = exists.get(r.as_str()) {
            out.rejected.push((file_name(&c.rel).trim_end_matches(".txt").to_string(), origin_label(ctx, c.origin)));
        }
    }
    // Where Pandora outputs are: every origin with its bookkeeping (winning or not).
    let mut cands: HashMap<u32, PandoraOutputCand> = HashMap::new();
    for c in ctx.all.iter().filter(|c| matches!(c.kind, Kind::PandoraLog | Kind::PandoraActive | Kind::PandoraPrevious)) {
        if ctx.origins[c.origin as usize].kind == OriginKind::GameData {
            continue;
        }
        let e = cands.entry(c.origin).or_insert(PandoraOutputCand { origin: c.origin, engine_log: None, active: None, previous: None });
        let s = Some(stamp(ctx, c));
        match c.kind {
            Kind::PandoraLog => e.engine_log = s,
            Kind::PandoraActive => e.active = s,
            _ => e.previous = s,
        }
    }
    let mut v: Vec<PandoraOutputCand> = cands
        .into_values()
        .filter(|c| c.active.is_some() || c.previous.is_some())
        .collect();
    v.sort_by_key(|c| std::cmp::Reverse(c.origin));
    out.outputs = v;
    out
}

/// BodySlide's inputs (§1.4, §3.3).
fn bodyslide<'a>(ctx: &'a CheckCtx, keys: &'a [String], light: bool) -> BodySlideSnap {
    let mut out = BodySlideSnap { light, ..BodySlideSnap::default() };
    // ShapeData folders: one hash per folder (`shapedata\<folder>\…`).
    let mut folders: HashMap<String, Acc> = HashMap::new();
    for c in ctx.winners.iter().filter(|c| c.kind == Kind::BsShape && !light) {
        let Some(folder) = c.folded.split('\\').nth(3) else { continue };
        folders.entry(folder.to_string()).or_default().add(keys, c);
    }
    let folder_units: HashMap<String, (u64, usize, u64, u64)> = folders
        .into_iter()
        .map(|(k, a)| {
            let h = rg::unit_hash(&a.files);
            (k, (h, a.files.len(), a.newest, a.newest_mtime))
        })
        .collect();
    out.shape_folders = folder_units.len();
    out.input_files = ctx
        .winners
        .iter()
        .filter(|c| matches!(c.kind, Kind::BsShape | Kind::Osp | Kind::BsGroup | Kind::BsPreset))
        .count();
    // Slider sets: the project that wins the set name (the highest priority).
    let mut sets: HashMap<String, SetSnap> = HashMap::new();
    let mut osps: Vec<&&Cand> = ctx.winners.iter().filter(|c| c.kind == Kind::Osp).collect();
    osps.sort_by(|a, b| (a.origin, &a.folded).cmp(&(b.origin, &b.folded)));
    for c in osps {
        let Some(Facts::Osp { sets: rows }) = ctx.small.get(&(c.origin, c.folded.as_str(), c.kind)) else { continue };
        let osp_name = file_name(&c.rel).to_string();
        for (name, output, gen_weights, data_folders) in rows {
            let mut h = rg::Fnv::new();
            h.write(c.folded.as_bytes());
            h.write_u64(c.size);
            h.write_u64(c.mtime);
            h.write(keys[c.origin as usize].as_bytes());
            let mut files = 1usize;
            let mut newest = c.mtime.max(c.ctime);
            let mut newest_mtime = c.mtime;
            for f in data_folders {
                let k = f.to_lowercase().replace('/', "\\");
                h.write(k.as_bytes());
                if let Some((fh, n, nw, nm)) = folder_units.get(&k) {
                    h.write_u64(*fh);
                    files += n;
                    newest = newest.max(*nw);
                    newest_mtime = newest_mtime.max(*nm);
                } else {
                    h.write(b"missing");
                }
            }
            let winner = output.as_ref().and_then(|o| {
                ["_1.nif", "_0.nif", ".nif"].iter().find_map(|s| ctx.input.index.winner(&format!("{o}{s}")))
            });
            let text = format!("{osp_name} {name}");
            let family = body_family(&text).or_else(|| body_family(ctx.origin_name(c.origin)));
            let unit = Unit {
                id: format!("set:{}", name.to_lowercase()),
                label: name.clone(),
                hash: h.finish(),
                providers: vec![origin_label(ctx, c.origin)],
                files,
                newest,
                newest_mtime,
                count: 1,
                key: name.to_lowercase(),
            };
            sets.insert(
                name.to_lowercase(),
                SetSnap { unit, origin: c.origin, osp: osp_name.clone(), output: output.clone(), winner, gen_weights: *gen_weights, family },
            );
        }
    }
    let mut sets: Vec<SetSnap> = sets.into_values().collect();
    sets.sort_by(|a, b| a.unit.id.cmp(&b.unit.id));
    out.sets = sets;
    // Presets and groups. A preset name in two files is one unit: the file of the highest
    // priority (then the last by path) wins, as for the slider sets.
    let mut preset_files: Vec<&&Cand> = ctx.winners.iter().filter(|c| matches!(c.kind, Kind::BsPreset | Kind::BsGroup)).collect();
    preset_files.sort_by(|a, b| (a.origin, &a.folded).cmp(&(b.origin, &b.folded)));
    let mut presets: HashMap<String, (Unit, Option<String>, Vec<String>)> = HashMap::new();
    for c in preset_files {
        match ctx.small.get(&(c.origin, c.folded.as_str(), c.kind)) {
            Some(Facts::BsPresets { presets: found }) => {
                for (name, set, groups) in found {
                    let mut acc = Acc::default();
                    acc.add(keys, c);
                    let mut u = acc.unit(ctx, format!("preset:{}", name.to_lowercase()), name.clone(), name.to_lowercase(), 0, None);
                    let mut h = rg::Fnv::new();
                    h.write_u64(u.hash);
                    h.write(name.as_bytes());
                    u.hash = h.finish();
                    presets.insert(u.id.clone(), (u, set.clone(), groups.clone()));
                }
            }
            Some(Facts::BsGroups { groups }) => out.groups.extend(groups.iter().cloned()),
            _ => {}
        }
    }
    out.presets = presets.into_values().collect();
    out.presets.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    for c in ctx.winners.iter().filter(|c| c.kind == Kind::BsMeta) {
        out.meta.insert(file_name(&c.folded).to_string(), stamp(ctx, c));
    }
    out
}

/// The active plugins in load order, with their record facts.
fn plugins(ctx: &CheckCtx, world: &HashMap<(u32, &str), Facts>, input: &ScanInput) -> Vec<PluginSnap> {
    let by_name: HashMap<&str, &Cand> = ctx
        .winners
        .iter()
        .filter(|c| c.kind == Kind::Plugin)
        .map(|c| (c.folded.as_str(), *c))
        .collect();
    let mut out = Vec::new();
    for p in input.plugins.plugins.iter().filter(|p| p.active || p.force_loaded) {
        let folded = fold_case(&p.name).into_owned();
        let Some(c) = by_name.get(folded.as_str()) else { continue };
        let w = match world.get(&(c.origin, c.folded.as_str())) {
            Some(Facts::World { ok: true, top, wrld, refr, land, cell, worlds }) => Some(WorldLite {
                top: top.clone(),
                wrld: *wrld,
                refr: *refr,
                land: *land,
                cell: *cell,
                worlds: *worlds,
            }),
            _ => None,
        };
        out.push(PluginSnap {
            name: p.name.clone(),
            origin: c.origin,
            size: c.size,
            mtime: c.mtime,
            ctime: c.ctime,
            primary: p.primary,
            masters: p.masters.clone(),
            world: w,
        });
    }
    out
}
