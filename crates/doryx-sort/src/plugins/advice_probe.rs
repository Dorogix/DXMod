//! Research probe for «Умные патчи» (`docs\notes\smart-patches-design.md`): which LOOT
//! masterlist messages, incompatibilities, requirements and dirty entries fire on the real
//! build, evaluated by libloot itself through DXMod's own [`Session`] and condition view.
//!
//! Read-only: the build is only read (profile, `dxmod\` and `overwrite` are stamped before and
//! after and must be unchanged). Scratch folders go under `DXMOD_PROBE_LOOT` (a LOOT data folder
//! with `skyrimse\masterlist.yaml` + `prelude.yaml`, outside the build); the JSON report goes to
//! `DXMOD_PROBE_OUT` (keep it out of the repo: it holds masterlist message texts, CC BY-NC-SA).
//!
//! Conditions are evaluated twice: with the view as it is today, then with the enabled mods'
//! `Root\` files mapped to `../` (Root Builder deployment); the report keeps both. With
//! `DXMOD_PROBE_CROSSCHECK=1` the view is also compared with "every mod folder as a data path".
//!
//! `set DXMOD_PROBE_LOOT=…& set DXMOD_PROBE_OUT=…\advice.json&
//!  cargo test -p doryx-sort --release --no-default-features --features plugins -- --ignored --nocapture real_build_loot_advice`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use doryx_core::text::fold_case;
use doryx_core::{Instance, ModEntry, PluginList};
use libloot::metadata::{Message, MessageType, PluginMetadata, select_message_content};
use libloot::{EvalMode, MergeMode};
use plugins_regex::{Regex, RegexBuilder};
use serde_json::{Value, json};

use super::PluginsContext;
use super::items::{Items, has_plugin_extension};
use super::loot::Session;
use super::view::{self, Func, PathRef};

const REAL: &str = r"D:\TrueAE\TRUEAE_V54_EXT";
const PROFILE: &str = "V5.4 NO-LORE";

/// A prelude message template: `&anchor`, its type and the English text as a regex whose
/// groups are the `{n}` substitutions.
struct Template {
    anchor: String,
    re: Regex,
    literal: usize,
}

/// The English message templates of the prelude (every one is a single-quoted line).
fn templates(prelude: &Path) -> Vec<Template> {
    let text = fs::read_to_string(prelude).unwrap();
    let mut out = Vec::new();
    let mut anchor: Option<String> = None;
    let mut en_next = false;
    for line in text.lines() {
        if let Some(a) = line.strip_prefix("  - &") {
            anchor = Some(a.trim().to_owned());
            en_next = false;
            continue;
        }
        let t = line.trim();
        if t == "- lang: en" {
            en_next = true;
            continue;
        }
        if !en_next {
            continue;
        }
        en_next = false;
        let (Some(a), Some(s)) = (anchor.take(), t.strip_prefix("text: '").and_then(|s| s.strip_suffix('\''))) else {
            continue;
        };
        let s = s.replace("''", "'");
        let mut pat = String::from("^");
        let mut literal = 0;
        let mut rest = s.as_str();
        while let Some(k) = rest.find('{') {
            let b = rest.as_bytes();
            if k + 2 < b.len() && b[k + 1].is_ascii_digit() && b[k + 2] == b'}' {
                pat.push_str(&plugins_regex::escape(&rest[..k]));
                literal += k;
                pat.push_str("(.*?)");
                rest = &rest[k + 3..];
            } else {
                pat.push_str(&plugins_regex::escape(&rest[..=k]));
                literal += k + 1;
                rest = &rest[k + 1..];
            }
        }
        pat.push_str(&plugins_regex::escape(rest));
        literal += rest.len();
        pat.push('$');
        let re = RegexBuilder::new(&pat).dot_matches_new_line(true).build().unwrap();
        out.push(Template { anchor: a, re, literal });
    }
    // The most specific template first («Use only one {0}.» before «Use {0} version.»).
    out.sort_by_key(|t| std::cmp::Reverse(t.literal));
    out
}

/// (anchor or "custom", substitutions).
fn classify(text: &str, ts: &[Template]) -> (String, Vec<String>) {
    for t in ts {
        if let Some(c) = t.re.captures(text) {
            let subs = c.iter().skip(1).map(|m| m.map_or(String::new(), |m| m.as_str().to_owned())).collect();
            return (t.anchor.clone(), subs);
        }
    }
    ("custom".into(), Vec::new())
}

fn type_name(t: MessageType) -> &'static str {
    match t {
        MessageType::Say => "say",
        MessageType::Warn => "warn",
        MessageType::Error => "error",
    }
}

fn english(m: &Message) -> String {
    select_message_content(m.content(), "en").map(|c| c.text().to_owned()).unwrap_or_default()
}

fn russian(m: &Message) -> Option<String> {
    m.content().iter().find(|c| c.language() == "ru").map(|c| c.text().to_owned())
}

/// Literal path / plugin arguments inside every `not …` operand of a condition: what must be
/// absent for the message to fire (usually the patch itself).
fn negated(cond: &str) -> Vec<PathRef> {
    let b = cond.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = cond[i..].find("not ") {
        let start = i + p;
        let word_start = start == 0 || !(b[start - 1].is_ascii_alphanumeric() || b[start - 1] == b'_');
        i = start + 4;
        if !word_start {
            continue;
        }
        let mut j = i;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        // The operand: a parenthesised group or one function call; scan to its closing paren.
        let mut depth = 0i32;
        let mut in_str = false;
        let mut k = j;
        while k < b.len() {
            let c = b[k];
            if c == b'"' {
                in_str = !in_str;
            } else if !in_str {
                if c == b'(' {
                    depth += 1;
                } else if c == b')' {
                    depth -= 1;
                    if depth == 0 {
                        k += 1;
                        break;
                    }
                    if depth < 0 {
                        break;
                    }
                }
            }
            k += 1;
        }
        view::extract(&cond[j..k.min(b.len())], &mut out);
        i = k.max(i);
    }
    out
}

fn links(text: &str) -> Vec<String> {
    let re = Regex::new(r#"https?://[^\s)\]"']+"#).unwrap();
    let mut v: Vec<String> = re.find_iter(text).map(|m| m.as_str().trim_end_matches(['.', ',']).to_owned()).collect();
    v.dedup();
    v
}

/// `(game domain, mod id)` of a Nexus mod page link.
fn nexus_id(url: &str) -> Option<(String, i64)> {
    let re = Regex::new(r"(?i)nexusmods\.com/([a-z0-9]+)/mods/(\d+)").unwrap();
    let c = re.captures(url)?;
    Some((c[1].to_lowercase(), c[2].parse().ok()?))
}

/// The Nexus mod id in an archive file name, a test-only mirror of
/// `doryx_install::archive::layout::parse_archive_name`: `Name 12345 1.2 2026-11-02T00-39Z hash.7z`
/// (Nexus app) or `Name-12345-1-2-1700000000.7z` (classic).
pub(super) fn archive_nexus_id(path: &str) -> Option<i64> {
    let file = path.rsplit(['/', '\\']).next()?;
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let tokens: Vec<&str> = stem.split(' ').collect();
    let is_time = |t: &str| t.len() >= 17 && t.as_bytes()[4] == b'-' && t.contains('T') && t.ends_with('Z');
    let mut end = tokens.len();
    let timed = end >= 5 && is_time(tokens[end - 2]);
    if timed {
        end -= 2;
    }
    if end >= 3 {
        let (id, ver) = (tokens[end - 2], tokens[end - 1]);
        let ver_like = ver.starts_with(|c: char| c.is_ascii_digit())
            || (ver.len() >= 2 && ver.starts_with(['v', 'V']) && ver[1..].starts_with(|c: char| c.is_ascii_digit()));
        if id.len() >= 3 && id.bytes().all(|b| b.is_ascii_digit()) && (ver_like || timed) {
            return id.parse().ok();
        }
    }
    // The Nexus app's date «2026-08-30T15-53Z» is no «-<modid>-».
    if tokens.iter().any(|t| is_time(t)) {
        return None;
    }
    let parts: Vec<&str> = stem.split('-').collect();
    for i in 1..parts.len() {
        let id = parts[i];
        if id.len() < 2 || !id.bytes().all(|b| b.is_ascii_digit()) || parts[i - 1].ends_with(' ') {
            continue;
        }
        if i + 1 < parts.len() || id.len() >= 9 {
            return id.parse().ok();
        }
    }
    None
}

/// `(path, size, mtime)` of every file below `dir`.
fn stamp(dir: &Path) -> Vec<(String, u64, u128)> {
    let mut v = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                v.push((e.path().display().to_string(), m.len(), t));
            }
        }
    }
    v.sort();
    v
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

/// The conditions to evaluate, deduplicated; a condition's index is its place in `list`.
#[derive(Default)]
struct Conds {
    list: Vec<String>,
    index: HashMap<String, usize>,
}

impl Conds {
    fn add(&mut self, c: &str) -> usize {
        if let Some(&i) = self.index.get(c) {
            return i;
        }
        self.list.push(c.to_owned());
        self.index.insert(c.to_owned(), self.list.len() - 1);
        self.list.len() - 1
    }
}

#[test]
#[ignore = "reads D:\\TrueAE\\TRUEAE_V54_EXT (read-only); needs DXMOD_PROBE_LOOT and DXMOD_PROBE_OUT"]
fn real_build_loot_advice() {
    let loot = PathBuf::from(std::env::var_os("DXMOD_PROBE_LOOT").expect("DXMOD_PROBE_LOOT"));
    let out_path = PathBuf::from(std::env::var_os("DXMOD_PROBE_OUT").expect("DXMOD_PROBE_OUT"));
    assert!(!fold_case(&loot.to_string_lossy()).starts_with(&*fold_case(REAL)), "scratch inside the build");

    let t_all = Instant::now();
    let t = Instant::now();
    let inst = Instance::open(REAL).unwrap();
    let prof = inst.load_profile(Some(PROFILE)).unwrap();
    let watched = [prof.dir.clone(), inst.dir.join("dxmod"), inst.paths.overwrite.clone()];
    let before: Vec<_> = watched.iter().map(|d| stamp(d)).collect();
    let top_before = stamp_top(&inst.dir);
    let list = PluginList::load(&inst, &prof, None);
    let t_list = ms(t);
    let items = Items::new(&list);
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: &loot };
    let ts = templates(&loot.join("skyrimse").join("prelude.yaml"));

    // ---------------------------------------------------------------- 1. masterlist + raw metadata
    let t = Instant::now();
    let mut s = Session::open(&ctx, &items, &|_| {}).unwrap();
    assert!(s.masterlist, "masterlist not loaded: {:?}", s.warnings.iter().map(|w| &w.text).collect::<Vec<_>>());
    let t_open = ms(t);
    let t = Instant::now();
    let db = s.game().database();
    let (raw, general): (Vec<Option<PluginMetadata>>, Vec<Message>) = {
        let db = db.read().unwrap();
        let raw = (0..items.len())
            .map(|i| db.plugin_metadata(&items.names[i], MergeMode::WithoutUserMetadata, EvalMode::DoNotEvaluate).ok().flatten())
            .collect();
        let general = db.general_messages(MergeMode::WithoutUserMetadata, EvalMode::DoNotEvaluate).unwrap();
        (raw, general)
    };
    let t_lookup = ms(t);

    // Every condition LOOT would evaluate for these plugins, plus the file checks of LOOT's own
    // install-validity pass (requirements / incompatibilities) and libloot's dirty-info form.
    let mut conds = Conds::default();
    for md in raw.iter().flatten() {
        for m in md.messages() {
            if let Some(c) = m.condition() {
                conds.add(c);
            }
        }
        for f in md.requirements().iter().chain(md.incompatibilities()) {
            for c in f.condition().into_iter().chain(f.constraint()) {
                conds.add(c);
            }
            let n = f.name().as_str();
            conds.add(&format!("file(\"{n}\")"));
            if has_plugin_extension(n) {
                conds.add(&format!("active(\"{n}\")"));
            }
        }
        if !md.is_regex_plugin() {
            for d in md.dirty_info().iter().chain(md.clean_info()) {
                let base = format!("checksum(\"{}\", {:08X})", md.name(), d.crc());
                conds.add(&base);
                if let Some(c) = d.condition() {
                    conds.add(c);
                    conds.add(&format!("{base} and ({c})"));
                }
            }
        }
    }
    for m in &general {
        if let Some(c) = m.condition() {
            conds.add(c);
        }
    }

    // ---------------------------------------------------------------- 2. condition view + headers
    let t = Instant::now();
    s.prepare_view(&ctx, &conds.list, &HashSet::new()).unwrap();
    let t_view = ms(t);
    let view_stats = format!("{:?}", s.view);
    let t = Instant::now();
    let all: Vec<usize> = (0..items.len()).collect();
    s.load(&ctx, &all, false, &|_, _| {});
    let t_headers = ms(t);
    let setup_warnings: Vec<String> = s.warnings.iter().map(|w| w.text.clone()).collect();
    let t = Instant::now();
    let baseline: Vec<bool> = conds.list.iter().map(|c| s.evaluate(c, "-")).collect();
    let t_eval = ms(t);
    let eval_errors: Vec<String> = s.warnings.iter().skip(setup_warnings.len()).map(|w| w.text.clone()).collect();

    // Root Builder files. The view today sends `../x` to the real game folder only, but this
    // build deploys SKSE, ENB and preloaders from enabled mods' `Root\` folders. libloot joins
    // `../x` to every additional data path first, so a copy of the winning `Root\x` in the
    // overlay's parent (the session scratch folder) is what LOOT would see after deployment.
    let t = Instant::now();
    let scratch = super::masterlist::masterlist_dir(&loot).join(format!("scratch-{}", std::process::id()));
    assert!(scratch.join("view").is_dir(), "scratch layout changed");
    let mut root_refs = Vec::new();
    for c in &conds.list {
        view::extract(c, &mut root_refs);
    }
    let mut root_rel: Vec<String> = root_refs
        .iter()
        .filter_map(|r| r.path.strip_prefix("../").map(str::to_owned))
        .filter(|r| !r.contains("..") && !r.contains(['*', '?', '|', '\\', ':']))
        .collect();
    root_rel.sort_by_key(|r| fold_case(r).into_owned());
    root_rel.dedup_by(|a, b| fold_case(a) == fold_case(b));
    let mut enabled: Vec<&ModEntry> = prof.mods.iter().filter(|m| m.enabled && !m.is_separator && m.path.is_some()).collect();
    enabled.sort_by_key(|m| std::cmp::Reverse(m.priority));
    let root_dir = |m: &ModEntry| -> Option<PathBuf> {
        fs::read_dir(m.path.as_ref()?)
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("root") && e.path().is_dir())
            .map(|e| e.path())
    };
    let roots: Vec<(String, PathBuf)> = enabled.iter().filter_map(|m| Some((m.name.clone(), root_dir(m)?))).collect();
    let mut root_mapped: Vec<Value> = Vec::new();
    for rel in &root_rel {
        let found = roots.iter().find_map(|(m, d)| {
            let p = d.join(rel);
            p.is_file().then(|| (m.clone(), p))
        });
        let Some((m, src)) = found else { continue };
        let dst = scratch.join(rel);
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        fs::copy(&src, &dst).unwrap();
        root_mapped.push(json!({ "path": format!("../{rel}"), "mod": m }));
    }
    db.write().unwrap().clear_condition_cache();
    let truth: Vec<bool> = conds.list.iter().map(|c| s.evaluate(c, "-")).collect();
    let t_root = ms(t);
    let root_diff: Vec<Value> = conds
        .list
        .iter()
        .zip(baseline.iter().zip(&truth))
        .filter(|(_, (a, b))| a != b)
        .map(|(c, (a, b))| json!({ "condition": c, "before": a, "after": b }))
        .collect();
    let holds = |c: Option<&str>| c.is_none_or(|c| truth[conds.index[c]]);

    // ---------------------------------------------------------------- 3. the owner's side
    let plugin_state: HashMap<String, (bool, String)> = list
        .plugins
        .iter()
        .map(|p| (fold_case(&p.name).into_owned(), (p.active || p.force_loaded, p.origin_name.clone())))
        .collect();
    let mut off_mod_plugins: HashMap<String, Vec<String>> = HashMap::new();
    // Nexus id -> (mod, enabled, where the id came from: `meta` = meta.ini `modid`, `archive` =
    // the installation archive's name when `modid` is 0 or another id).
    let mut by_nexus: HashMap<i64, Vec<(String, bool, &'static str)>> = HashMap::new();
    let downloads = &inst.paths.downloads;
    let mut archive_of: HashMap<String, (Option<String>, bool, Option<i64>)> = HashMap::new();
    for m in prof.mods.iter().filter(|m| !m.is_separator) {
        let id = m.meta.as_ref().and_then(|x| x.mod_id).filter(|&i| i > 0);
        if let Some(id) = id {
            by_nexus.entry(id).or_default().push((m.name.clone(), m.enabled, "meta"));
        }
        let file = m.meta.as_ref().and_then(|x| x.installation_file.clone()).filter(|f| !f.is_empty());
        if let Some(aid) = file.as_deref().and_then(archive_nexus_id).filter(|a| Some(*a) != id) {
            by_nexus.entry(aid).or_default().push((m.name.clone(), m.enabled, "archive"));
        }
        // MO2 stores the path it installed from (often another downloads folder): look there and
        // in the instance's downloads folder by file name.
        let present = file.as_ref().is_some_and(|f| {
            let p = Path::new(f);
            p.is_file() || p.file_name().is_some_and(|n| downloads.join(n).is_file())
        });
        archive_of.insert(m.name.clone(), (file, present, id));
        if m.enabled {
            continue;
        }
        let Some(path) = &m.path else { continue };
        let Ok(rd) = fs::read_dir(path) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if has_plugin_extension(&n) && e.file_type().is_ok_and(|t| t.is_file()) {
                off_mod_plugins.entry(fold_case(&n).into_owned()).or_default().push(m.name.clone());
            }
        }
    }
    let state_of = |name: &str| -> Value {
        let f = fold_case(name).into_owned();
        let in_list = plugin_state.get(&f).map(|(a, o)| json!({ "active": a, "mod": o }));
        let off = off_mod_plugins.get(&f).cloned().unwrap_or_default();
        json!({ "name": name, "list": in_list, "disabledMods": off })
    };

    // ---------------------------------------------------------------- 4. what fires
    let mut fired: Vec<Value> = Vec::new();
    let mut attached: BTreeMap<String, (usize, usize)> = BTreeMap::new(); // anchor -> (on active plugins, on inactive)
    let mut fired_kinds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut incs: Vec<Value> = Vec::new();
    let mut reqs: Vec<Value> = Vec::new();
    let mut dirty: Vec<Value> = Vec::new();
    let mut cleaning: Vec<Value> = Vec::new();
    let mut quiet: Vec<Value> = Vec::new();
    let mut with_md = (0usize, 0usize);
    for (i, md) in raw.iter().enumerate() {
        let Some(md) = md else { continue };
        let active = items.active[i];
        if active {
            with_md.0 += 1;
        } else {
            with_md.1 += 1;
        }
        let plugin = &items.names[i];
        let origin = list.plugins[i].origin_name.clone();
        let own_urls: Vec<String> = md.locations().iter().map(|l| l.url().to_owned()).collect();
        for m in md.messages() {
            let text = english(m);
            let (kind, subs) = classify(&text, &ts);
            let e = attached.entry(kind.clone()).or_default();
            if active { e.0 += 1 } else { e.1 += 1 }
            if !holds(m.condition()) {
                // Patch rules that do not fire: is the patch there (a negated plugin active), or
                // is the other mod missing?
                if kind.starts_with("patch") || kind.starts_with("compat") {
                    let neg: Vec<String> = m
                        .condition()
                        .map(negated)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|r| r.func == Func::Active && has_plugin_extension(&r.path))
                        .map(|r| r.path)
                        .collect();
                    let patch_active = neg.iter().any(|n| plugin_state.get(fold_case(n).as_ref()).is_some_and(|(a, _)| *a));
                    quiet.push(json!({ "plugin": plugin, "kind": kind, "sub0": subs.first(), "patchActive": patch_active, "condition": m.condition() }));
                }
                continue;
            }
            let e = fired_kinds.entry(kind.clone()).or_default();
            if active { e.0 += 1 } else { e.1 += 1 }
            let link_list = links(&text);
            let ids: Vec<Value> = link_list
                .iter()
                .filter_map(|u| nexus_id(u))
                .map(|(game, id)| {
                    let owner = if game == "skyrimspecialedition" { by_nexus.get(&id).cloned().unwrap_or_default() } else { Vec::new() };
                    json!({ "game": game, "id": id, "ownerMods": owner.iter().map(|(n, en, how)| json!({ "mod": n, "enabled": en, "how": how })).collect::<Vec<_>>() })
                })
                .collect();
            let neg: Vec<Value> = m
                .condition()
                .map(negated)
                .unwrap_or_default()
                .iter()
                .filter(|r| matches!(r.func, Func::Active | Func::File | Func::Readable | Func::Checksum | Func::IsMaster))
                .filter(|r| has_plugin_extension(&r.path) && !r.path.contains(['*', '\\', '?', '|']))
                .map(|r| state_of(&r.path))
                .collect();
            fired.push(json!({
                "plugin": plugin,
                "active": active,
                "mod": origin,
                "type": type_name(m.message_type()),
                "kind": kind,
                "subs": subs,
                "text": text,
                "ru": russian(m),
                "condition": m.condition(),
                "links": link_list,
                "nexus": ids,
                "negated": neg,
                "ownUrls": own_urls,
                "ownArchive": archive_of.get(&origin).map(|(f, p, id)| json!({ "file": f, "present": p, "modId": id })),
            }));
        }
        if !active {
            continue;
        }
        // LOOT's install-validity pass (GUI): a requirement missing, an incompatible file present.
        for f in md.requirements() {
            if !holds(f.condition()) {
                continue;
            }
            let n = f.name().as_str();
            let exists = truth[conds.index[&format!("file(\"{n}\")")]];
            let ok = exists && holds(f.constraint());
            let is_plugin = has_plugin_extension(n);
            let active_req = is_plugin && truth[conds.index[&format!("active(\"{n}\")")]];
            reqs.push(json!({
                "plugin": plugin, "mod": origin, "requires": n, "display": f.display_name(),
                "exists": exists, "constraintOk": holds(f.constraint()), "lootFires": !ok,
                "activeIfPlugin": active_req, "state": state_of(n),
            }));
        }
        for f in md.incompatibilities() {
            if !holds(f.condition()) {
                continue;
            }
            let n = f.name().as_str();
            let exists = truth[conds.index[&format!("file(\"{n}\")")]];
            let is_plugin = has_plugin_extension(n);
            let present = exists && (!is_plugin || truth[conds.index[&format!("active(\"{n}\")")]]);
            incs.push(json!({
                "plugin": plugin, "mod": origin, "incompatible": n, "display": f.display_name(),
                "exists": exists, "lootFires": present && holds(f.constraint()), "state": state_of(n),
                "detail": f.detail().first().map(|d| d.text().to_owned()),
            }));
        }
        if !md.is_regex_plugin() && !(md.dirty_info().is_empty() && md.clean_info().is_empty()) {
            let crc_holds = |crc: u32| truth[conds.index[&format!("checksum(\"{}\", {crc:08X})", md.name())]];
            cleaning.push(json!({
                "plugin": plugin, "path": list.plugins[i].path.display().to_string(),
                "dirty": md.dirty_info().iter().map(|d| json!([format!("{:08X}", d.crc()), crc_holds(d.crc())])).collect::<Vec<_>>(),
                "clean": md.clean_info().iter().map(|d| json!([format!("{:08X}", d.crc()), crc_holds(d.crc())])).collect::<Vec<_>>(),
            }));
        }
        if !md.is_regex_plugin() {
            for d in md.dirty_info() {
                let base = format!("checksum(\"{}\", {:08X})", md.name(), d.crc());
                let c = d.condition().map_or(base.clone(), |c| format!("{base} and ({c})"));
                if truth[conds.index[&c]] {
                    dirty.push(json!({
                        "plugin": plugin, "mod": origin, "itm": d.itm_count(), "udr": d.deleted_reference_count(),
                        "navmesh": d.deleted_navmesh_count(), "util": d.cleaning_utility(),
                    }));
                }
            }
        }
    }
    let general_fired: Vec<Value> = general
        .iter()
        .filter(|m| holds(m.condition()))
        .map(|m| {
            let text = english(m);
            let (kind, _) = classify(&text, &ts);
            json!({ "type": type_name(m.message_type()), "kind": kind, "text": text, "condition": m.condition() })
        })
        .collect();
    let t_total = ms(t_all);
    drop(s);

    // Cross-check of the view: every mod folder as a data path (what LOOT sees inside MO2's VFS,
    // except regex conditions, where the interpreter stops at the first folder lacking the
    // directory). Compared with the view before the Root mapping. Slow (~tens of seconds).
    let mut crosscheck = Value::Null;
    if std::env::var_os("DXMOD_PROBE_CROSSCHECK").is_some() {
        let t = Instant::now();
        let mut s2 = Session::open(&ctx, &items, &|_| {}).unwrap();
        s2.use_all_origins(&ctx);
        s2.load(&ctx, &all, false, &|_, _| {});
        let other: Vec<bool> = conds.list.iter().map(|c| s2.evaluate(c, "-")).collect();
        drop(s2);
        let differ: Vec<Value> = conds
            .list
            .iter()
            .zip(baseline.iter().zip(&other))
            .filter(|(_, (a, b))| a != b)
            .map(|(c, (a, b))| json!({ "condition": c, "view": a, "allOrigins": b }))
            .collect();
        eprintln!("cross-check (all origins): {} of {} conditions differ, {} ms", differ.len(), conds.list.len(), ms(t));
        crosscheck = json!({ "differ": differ, "ms": ms(t) });
    }

    let after: Vec<_> = watched.iter().map(|d| stamp(d)).collect();
    assert_eq!(before, after, "the build changed");
    assert_eq!(top_before, stamp_top(&inst.dir), "the instance folder changed");

    let report = json!({
        "profile": PROFILE,
        "plugins": { "total": items.len(), "active": items.active.iter().filter(|&&a| a).count(),
                     "withMetadataActive": with_md.0, "withMetadataInactive": with_md.1 },
        "conditions": { "count": conds.list.len(), "true": truth.iter().filter(|&&x| x).count(), "errors": eval_errors },
        "setupWarnings": setup_warnings,
        "rootMapped": root_mapped,
        "rootDiff": root_diff,
        "rootMs": t_root,
        "rootFolders": roots.len(),
        "crosscheck": crosscheck,
        "templates": ts.len(),
        "view": view_stats,
        "timingsMs": { "instanceAndList": t_list, "openMasterlist": t_open, "metadataLookup": t_lookup,
                       "view": t_view, "headers": t_headers, "evaluate": t_eval, "total": t_total },
        "attached": attached.iter().map(|(k, (a, b))| (k.clone(), json!([a, b]))).collect::<serde_json::Map<_, _>>(),
        "firedKinds": fired_kinds.iter().map(|(k, (a, b))| (k.clone(), json!([a, b]))).collect::<serde_json::Map<_, _>>(),
        "fired": fired,
        "requirements": reqs,
        "incompatibilities": incs,
        "dirty": dirty,
        "cleaning": cleaning,
        "quiet": quiet,
        "general": general_fired,
    });
    fs::write(&out_path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    eprintln!(
        "plugins {} (active {}), with metadata {}/{} (active/inactive); {} conditions ({} true, {} errors)",
        items.len(),
        report["plugins"]["active"],
        with_md.0,
        with_md.1,
        conds.list.len(),
        report["conditions"]["true"],
        report["conditions"]["errors"].as_array().map_or(0, Vec::len)
    );
    eprintln!("timings ms: {}", report["timingsMs"]);
    eprintln!("view: {view_stats}");
    eprintln!("Root folders {}: {} `../` files mapped, {} conditions changed ({t_root} ms)", roots.len(), root_mapped.len(), root_diff.len());
    for (k, (a, b)) in &fired_kinds {
        let (pa, pb) = attached[k];
        eprintln!("  {k:<32} fired {a:>4} active / {b:>3} inactive   (attached {pa} / {pb})");
    }
    eprintln!(
        "requirements: {} checked, {} LOOT would flag; incompatibilities: {} checked, {} LOOT would flag; dirty: {}; general: {}",
        reqs.len(),
        reqs.iter().filter(|r| r["lootFires"] == true).count(),
        incs.len(),
        incs.iter().filter(|r| r["lootFires"] == true).count(),
        dirty.len(),
        general_fired.len()
    );
    eprintln!("report: {}", out_path.display());
}

/// The production «Советы LOOT» ([`super::advice`]) on the real build, read-only: the same
/// session as the app (Root folders as the deployment layers them, Nexus ids from `meta.ini` and
/// archive names). Prints counts, titles and timings (no masterlist texts).
///
/// `set DXMOD_PROBE_LOOT=…& cargo test -p doryx-sort --release --no-default-features --features plugins -- --ignored --nocapture real_build_advice`
#[test]
#[ignore = "reads D:\\TrueAE\\TRUEAE_V54_EXT (read-only); needs DXMOD_PROBE_LOOT"]
fn real_build_advice() {
    use super::{AdviceGroup, AdviceInput, PatchStatus, advice};
    let loot = PathBuf::from(std::env::var_os("DXMOD_PROBE_LOOT").expect("DXMOD_PROBE_LOOT"));
    assert!(!fold_case(&loot.to_string_lossy()).starts_with(&*fold_case(REAL)), "scratch inside the build");
    let t = Instant::now();
    let inst = Instance::open(REAL).unwrap();
    let prof = inst.load_profile(Some(PROFILE)).unwrap();
    let watched = [prof.dir.clone(), inst.dir.join("dxmod"), inst.paths.overwrite.clone()];
    let before: Vec<_> = watched.iter().map(|d| stamp(d)).collect();
    let top_before = stamp_top(&inst.dir);
    let list = PluginList::load(&inst, &prof, None);
    let t_list = ms(t);
    // As the app: `overwrite\Root`, then enabled mods with a `Root` folder, highest priority first.
    let t = Instant::now();
    let mut enabled: Vec<&ModEntry> = prof.mods.iter().filter(|m| m.enabled && !m.is_separator && m.path.is_some()).collect();
    enabled.sort_by_key(|m| std::cmp::Reverse(m.priority));
    let mut roots: Vec<PathBuf> = vec![inst.paths.overwrite.join("Root")];
    roots.extend(enabled.iter().filter_map(|m| m.path.as_ref().map(|p| p.join("Root"))));
    roots.retain(|r| r.is_dir());
    let t_roots = ms(t);
    let ids = |m: &ModEntry| -> Vec<i64> {
        let meta = m.meta.as_ref();
        let mut v: Vec<i64> = meta.and_then(|x| x.mod_id).filter(|&i| i > 0).into_iter().collect();
        v.extend(meta.and_then(|x| x.installation_file.as_deref()).and_then(archive_nexus_id));
        v
    };
    let ctx = PluginsContext { instance: &inst, profile: &prof, plugins: &list, rules: &[], loot_dir: &loot };
    let input = AdviceInput { roots: &roots, nexus_ids: &ids };
    let clock = Instant::now();
    let progress = |f: f32, s: &str| eprintln!("  [{:>3.0}%] {:>7.1} ms  {s}", f * 100.0, ms(clock));
    let t = Instant::now();
    let a = advice(&ctx, &input, &progress).unwrap();
    let t_advice = ms(t);
    let t = Instant::now();
    let again = advice(&ctx, &input, &|_, _| {}).unwrap();
    let t_again = ms(t);
    assert_eq!(a.items, again.items, "two runs, same advice");

    let after: Vec<_> = watched.iter().map(|d| stamp(d)).collect();
    assert_eq!(before, after, "the build changed");
    assert_eq!(top_before, stamp_top(&inst.dir), "the instance folder changed");

    eprintln!("plugins {} (active {}), Root folders {}; notes {:?}", list.plugins.len(), list.counts.active, roots.len(), a.notes);
    eprintln!("timings ms: list {t_list}, roots {t_roots}, advice {t_advice} (repeat {t_again}), core {} ms", a.ms);
    eprintln!("counts: {:?}; items {}", a.counts, a.items.len());
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for it in &a.items {
        let anchor = it.id.split('|').nth(1).unwrap_or("?");
        *by.entry(format!("{:?}/{:?} {anchor} {:?}", it.group, it.severity, it.status)).or_default() += 1;
    }
    for (k, n) in &by {
        eprintln!("  {n:>3}  {k}");
    }
    let patch = |s: PatchStatus| a.items.iter().filter(|i| i.group == AdviceGroup::Patch && i.status == Some(s)).count();
    eprintln!(
        "patch messages {}: absent {}, covered {}, disabled {}, in-installer {}; hubs {} (installed {})",
        a.items.iter().filter(|i| i.group == AdviceGroup::Patch).count(),
        patch(PatchStatus::Absent),
        patch(PatchStatus::Covered),
        patch(PatchStatus::Disabled),
        patch(PatchStatus::InInstaller),
        a.items.iter().filter(|i| i.group == AdviceGroup::PatchHub).count(),
        a.items.iter().filter(|i| i.status == Some(PatchStatus::HubInstalled)).count(),
    );
    for it in a.items.iter().filter(|i| matches!(i.group, AdviceGroup::Patch | AdviceGroup::PatchHub | AdviceGroup::Redundant)) {
        eprintln!("  {:?} {:?} | {} | {:?} | {:?}", it.group, it.status, it.title, it.nexus_mod_id, it.action);
        for e in it.evidence.iter().filter(|e| !e.starts_with("условие LOOT")) {
            eprintln!("      {e}");
        }
    }
}

/// Files directly in the instance folder (`ModOrganizer.ini`, …).
fn stamp_top(dir: &Path) -> Vec<(String, u64, u128)> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| {
                let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                (e.path().display().to_string(), m.len(), t)
            })
        })
        .collect();
    v.sort();
    v
}

#[test]
fn templates_and_negations() {
    let dir = std::env::temp_dir().join(format!("dxmod-advice-probe-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("prelude.yaml");
    fs::write(
        &p,
        "common:\n  - &useX\n    type: warn\n    content:\n      - lang: en\n        text: 'Use {0} instead.'\n  \
         - &patchX\n    type: say\n    content:\n      - lang: en\n        text: 'You seem to be using **{0}**, but you have not enabled a patch: {1}'\n      \
         - lang: ru\n        text: 'x'\n",
    )
    .unwrap();
    let ts = templates(&p);
    let _ = fs::remove_file(&p);
    let _ = fs::remove_dir(&dir);
    assert_eq!(ts.len(), 2);
    let (k, subs) = classify(
        "You seem to be using **Majestic Mountains**, but you have not enabled a patch: [P](https://www.nexusmods.com/skyrimspecialedition/mods/36248/)",
        &ts,
    );
    assert_eq!(k, "patchX");
    assert_eq!(subs[0], "Majestic Mountains");
    assert_eq!(nexus_id(&links(&subs[1])[0]), Some(("skyrimspecialedition".into(), 36248)));
    assert_eq!(classify("Use Foo instead.", &ts).0, "useX");
    assert_eq!(classify("Something else.", &ts).0, "custom");
    let n: Vec<String> = negated(r#"active("A.esp") and not active("B.esp") and not (file("C.esp") or active("D.esm")) and notactive("E.esp")"#)
        .into_iter()
        .map(|r| r.path)
        .collect();
    assert_eq!(n, ["B.esp", "C.esp", "D.esm"]);
    assert_eq!(archive_nexus_id("D:/Downloads/kryptopyr's Patch Hub Installer 19518 4.4.1 2026-07-06T03-21Z Sx9oEw3pj.7z"), Some(19518));
    assert_eq!(archive_nexus_id("D:/Downloads/Kryptopyr's Patch Hub-86287-4-2-4-1755077909.zip"), Some(86287));
    assert_eq!(archive_nexus_id("Some Mod 2024.7z"), None);
}
