//! «Коллекции Nexus», stage E1: a collection's `collection.json` (Vortex's format, design note
//! `docs\notes\collections-import-design.md` §1) turned into a DXMod recipe — the same `recipe.json`
//! types and the same zip layout as the export ([`super::export`]), so D1 «План» reads it unchanged.
//!
//! - The first line is the section «Коллекция «<name>»» (a separator); then the collection's mods,
//!   ordered by its `modRules` before / after ([`doryx_sort::order::reorder`]: as few moves from the
//!   collection's own list as the rules allow; `A before B` = A higher in MO2's list, B wins).
//!   A rule's mods are found by `tag`, then `fileMD5` / `md5Hint`, then `repo` mod + file id, then
//!   `logicalFileName`, then `fileExpression`; a rule naming no mod of the recipe is skipped (counted);
//!   a cycle loses its later rule and is reported with its mods' names.
//! - Sources: `nexus` → Nexus (mod id, file id, size, MD5, version, the `updatePolicy` — «exact»
//!   when it is missing or the mod has `hashes`), `bundle` → the files of
//!   `bundled\<fileExpression>\…` carried as `files/mods/<mod>/…`, `direct` / `browse` / `manual` →
//!   manual with the link and the author's instructions. FOMOD `choices` → recorded steps by names
//!   (`optionIdx` keeps the indices).
//! - Stage E4: `patches` (path → CRC-32 of the file the author patched) → the line's `patches`,
//!   each `.diff` of `patches\<mod name>\<path>.diff` carried as `files/patches/<line>/<path>.diff`
//!   (one the archive lacks stays named, without its file); `hashes` (Replicate) → the line's
//!   `hashes`.
//! - Optional mods: left out (counted) or lines switched off.
//! - Plugins: the collection's `plugins` in the author's order, `enabled: false` not active.
//! - `INI Tweaks\…` → `files/ini-tweaks/…`; the original `collection.json` → `collection/collection.json`;
//!   the rest (plugin rules, phases, policies, file overrides) in `recipe.json` `collection`.
//! - The profile: its own INIs and saves (`localSettings` / `localSaves`, stage E2).

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use doryx_core::text::{eq_fold, fold_case};
use doryx_sort::order::reorder;
use doryx_sort::{Confidence, Constraint};
use serde_json::{Value, json};

use super::export::{
    self, BaseJson, FomodJson, GameJson, HashJson, ModLineJson, PatchJson, PluginsJson, ProfileJson,
    ProfileSettingsJson, RecipeJson, SourceJson, TempGuard, TreeFile, add_bytes, add_file,
    bundle_path, patches_path, tree_files,
};
use super::fomod_choices::FomodStepChoice;
use super::scan::{runtime_of, web_link};
use crate::api::{CollectionConverted, CollectionOptional};

/// Where the original `collection.json` goes in the recipe.
pub const COLLECTION_JSON: &str = "collection/collection.json";
/// Where the collection's INI tweaks go in the recipe.
pub const INI_TWEAKS_PREFIX: &str = "files/ini-tweaks/";
/// The archive's folders.
pub const BUNDLED_DIR: &str = "bundled";
pub const INI_TWEAKS_DIR: &str = "INI Tweaks";
pub const PATCHES_DIR: &str = "patches";
/// The prefix of an optional INI tweak.
const OPTIONAL_TWEAK: &str = "(optional).";
/// Longest mod folder name made from a collection's mod name.
const NAME_MAX: usize = 120;

/// What the collection is, beyond its `collection.json`.
#[derive(Debug, Clone)]
pub struct Meta {
    pub domain: String,
    pub slug: String,
    pub revision: u32,
    pub url: String,
    /// The revision is 18+ (Nexus's `adultContent`).
    pub adult: bool,
    /// The name and author Nexus gives (used when `collection.json` lacks them).
    pub name: String,
    pub author: String,
    /// Nexus's `gameVersions` (used when `info.gameVersions` is missing).
    pub game_versions: Vec<String>,
}

/// A converted collection: the recipe's `recipe.json`, the files it carries, the counts.
#[derive(Debug, Clone)]
pub struct Converted {
    pub json: RecipeJson,
    /// (name inside the zip, file on disk, size).
    pub files: Vec<TreeFile>,
    pub readme: String,
    pub converted: CollectionConverted,
    pub warnings: Vec<String>,
}

/// «у 1 мода», «у 2 модов», «у 21 мода».
/// «он перенесён» for one mod, «они перенесены» for more.
fn moved_as(n: usize) -> &'static str {
    if n == 1 { "он перенесён" } else { "они перенесены" }
}

pub fn mods_gen(n: usize) -> String {
    let word = if n % 10 == 1 && n % 100 != 11 { "мода" } else { "модов" };
    format!("у {n} {word}")
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn id(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|&n| n > 0)
}

fn size(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// A folder name of a collection's mod name: characters Windows forbids become «_», no leading or
/// trailing dot or space, at most [`NAME_MAX`] characters, never a device name.
pub fn folder_name(name: &str, fallback: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cut: String = mapped.trim().chars().take(NAME_MAX).collect();
    let mut s = cut.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        s = fallback.to_string();
    }
    if export::device_name(&s) {
        s.insert(0, '_');
    }
    s
}

/// `name`, or `name (2)`, `name (3)`… — not taken yet (case-insensitive).
fn unique(name: String, taken: &mut HashSet<String>) -> String {
    let mut out = name.clone();
    let mut n = 2;
    while !taken.insert(fold_case(&out).into_owned()) {
        out = format!("{name} ({n})");
        n += 1;
    }
    out
}

/// What identifies a collection's mod for its rules.
#[derive(Debug, Default)]
struct Keys {
    tag: Option<String>,
    md5: Option<String>,
    mod_id: Option<i64>,
    file_id: Option<i64>,
    logical: Option<String>,
    expr: Option<String>,
}

fn lower(v: &Value) -> Option<String> {
    text(v).map(|s| s.to_lowercase())
}

fn keys_of(m: &Value) -> Keys {
    let s = &m["source"];
    Keys {
        tag: text(&s["tag"]),
        md5: lower(&s["md5"]),
        mod_id: id(&s["modId"]),
        file_id: id(&s["fileId"]),
        logical: lower(&s["logicalFilename"]).or_else(|| lower(&s["logicalFileName"])),
        expr: lower(&s["fileExpression"]),
    }
}

/// The mod a rule's reference names (index into `mods[]`): `tag`, then `fileMD5` / `md5Hint`, then
/// `repo` mod + file id, then `logicalFileName`, then `fileExpression`; a key that fits several
/// mods says nothing (the next one is tried).
fn match_ref(r: &Value, keys: &[Keys]) -> Option<usize> {
    let one = |f: &dyn Fn(&Keys) -> bool| {
        let mut it = keys.iter().enumerate().filter(|(_, k)| f(k)).map(|(i, _)| i);
        match (it.next(), it.next()) {
            (Some(i), None) => Some(i),
            _ => None,
        }
    };
    if let Some(tag) = text(&r["tag"])
        && let Some(i) = one(&|k| k.tag.as_deref() == Some(tag.as_str()))
    {
        return Some(i);
    }
    for md5 in [lower(&r["fileMD5"]), lower(&r["md5Hint"])].into_iter().flatten() {
        if let Some(i) = one(&|k| k.md5.as_deref() == Some(md5.as_str())) {
            return Some(i);
        }
    }
    let repo = &r["repo"];
    if let Some(m) = id(&repo["modId"]) {
        let f = id(&repo["fileId"]);
        if let Some(i) = one(&|k| k.mod_id == Some(m) && (f.is_none() || k.file_id == f)) {
            return Some(i);
        }
    }
    if let Some(l) = lower(&r["logicalFileName"]).or_else(|| lower(&r["logicalFilename"]))
        && let Some(i) = one(&|k| k.logical.as_deref() == Some(l.as_str()))
    {
        return Some(i);
    }
    if let Some(e) = lower(&r["fileExpression"])
        && let Some(i) = one(&|k| k.expr.as_deref() == Some(e.as_str()))
    {
        return Some(i);
    }
    None
}

/// The items of a rule cycle a dropped constraint closed: `above`, `below`, … back to `above`.
fn cycle_of(c: &Constraint, kept: &[&Constraint], n: usize) -> Vec<usize> {
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    for k in kept {
        succ[k.above].push(k.below);
    }
    let mut parent: Vec<Option<usize>> = vec![None; n];
    let mut seen = vec![false; n];
    let mut q = VecDeque::from([c.below]);
    seen[c.below] = true;
    while let Some(v) = q.pop_front() {
        if v == c.above {
            break;
        }
        for &w in &succ[v] {
            if !seen[w] {
                seen[w] = true;
                parent[w] = Some(v);
                q.push_back(w);
            }
        }
    }
    if !seen[c.above] {
        return vec![c.above, c.below];
    }
    // below → … → above, walked back from above.
    let mut path = vec![c.above];
    let mut at = c.above;
    while let Some(p) = parent[at] {
        path.push(p);
        at = p;
    }
    path.reverse();
    // path = [below, …, above]; the cycle from above: above, below, … (without the second above).
    let mut out = vec![c.above];
    out.extend(path.into_iter().take_while(|&v| v != c.above));
    out
}

/// The order of `n` mods (the collection's list order) by `rules` (pairs above / below), and the
/// cycles broken (as item lists).
pub fn order_by_rules(n: usize, rules: &[(usize, usize)]) -> (Vec<usize>, Vec<Vec<usize>>) {
    let constraints: Vec<Constraint> = rules
        .iter()
        .map(|&(above, below)| Constraint {
            above,
            below,
            confidence: Confidence::High,
            reason: String::new(),
            related: Vec::new(),
            rule_id: None,
        })
        .collect();
    let r = reorder(n, &vec![false; n], &constraints);
    let dropped: HashSet<usize> = r.dropped_cycle.iter().copied().collect();
    let kept: Vec<&Constraint> = constraints
        .iter()
        .enumerate()
        .filter(|(i, _)| !dropped.contains(i))
        .map(|(_, c)| c)
        .collect();
    let cycles = r.dropped_cycle.iter().map(|&ci| cycle_of(&constraints[ci], &kept, n)).collect();
    (r.order, cycles)
}

/// A folder of `dir` whose name is `name` in any case.
fn child_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.is_dir() {
        return Some(exact);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| eq_fold(&e.file_name().to_string_lossy(), name) && e.path().is_dir())
        .map(|e| e.path())
}

/// A path of a collection's archive or of a mod, folded for lookups (`\` and `/` alike).
fn path_key(p: &str) -> String {
    fold_case(&p.replace('\\', "/")).trim_matches('/').to_string()
}

/// The files of the archive's `patches\` folder by [`path_key`] (inside it).
fn patch_index(staging: &Path) -> Result<HashMap<String, (PathBuf, u64)>, String> {
    let Some(dir) = child_ci(staging, PATCHES_DIR) else {
        return Ok(HashMap::new());
    };
    Ok(tree_files(&dir, false)?.into_iter().map(|(rel, abs, sz)| (path_key(&rel), (abs, sz))).collect())
}

/// The binary patches of a collection's mod (`mod_name`: its `name` in `collection.json`, the
/// folder of its patches in the archive) as the line `line` carries them; their `.diff` files go
/// into `files`. Returns the patches and how many `.diff` files the archive lacked.
fn patches_of(
    m: &Value,
    mod_name: &str,
    line: &str,
    index: &HashMap<String, (PathBuf, u64)>,
    files: &mut Vec<TreeFile>,
) -> (Vec<PatchJson>, usize) {
    let Some(map) = m["patches"].as_object() else {
        return (Vec::new(), 0);
    };
    let base = patches_path(line);
    let mut entries: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let mut lacking = 0;
    for (path, crc) in map {
        let crc_text = crc.as_str().map(str::trim).unwrap_or("");
        let crc32 = doryx_install::bspatch::parse_crc(crc_text).map_or_else(|| crc_text.to_string(), |c| format!("{c:08X}"));
        let want = format!("{mod_name}/{path}.diff");
        let found = index.get(&path_key(&want)).or_else(|| {
            // The archive reader's own repair of names Windows forbids.
            let safe = doryx_install::archive::paths::sanitize(&format!("{PATCHES_DIR}/{want}")).ok()??;
            index.get(&path_key(safe.path.split_once('/')?.1))
        });
        // The entry: the mod's path made safe (a path leading out of the mod has none).
        let rel = doryx_install::archive::paths::sanitize(path).ok().flatten().map(|p| p.path);
        let diff = match (found, rel) {
            (Some((abs, sz)), Some(rel)) => {
                let entry = format!("{base}{rel}.diff");
                if entries.insert(fold_case(&entry).into_owned()) {
                    files.push((entry.clone(), abs.clone(), *sz));
                }
                Some(entry)
            }
            _ => {
                lacking += 1;
                None
            }
        };
        out.push(PatchJson {
            path: path.clone(),
            crc32,
            diff,
        });
    }
    (out, lacking)
}

/// The author's file list of a collection's mod (Replicate).
fn hashes_of(m: &Value) -> Vec<HashJson> {
    m["hashes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            let path = text(&h["path"])?;
            Some(HashJson {
                path,
                md5: lower(&h["md5"]),
                xxh64: text(&h["xxh64"]),
            })
        })
        .collect()
}

/// The FOMOD choices of a collection's mod: recorded steps by names, and the options' indices.
fn fomod_of(m: &Value) -> Option<FomodJson> {
    let c = &m["choices"];
    if c["type"].as_str().is_some_and(|t| !t.eq_ignore_ascii_case("fomod")) {
        return None;
    }
    let mut steps = Vec::new();
    let mut idx = Vec::new();
    for step in c["options"].as_array()? {
        let step_name = step["name"].as_str().unwrap_or("").to_string();
        for g in step["groups"].as_array().into_iter().flatten() {
            let choices = g["choices"].as_array().cloned().unwrap_or_default();
            steps.push(FomodStepChoice {
                step: step_name.clone(),
                group: g["name"].as_str().unwrap_or("").to_string(),
                options: choices.iter().map(|o| o["name"].as_str().unwrap_or("").to_string()).collect(),
            });
            idx.push(choices.iter().map(|o| o["idx"].as_i64().unwrap_or(-1)).collect());
        }
    }
    (!steps.is_empty()).then_some(FomodJson {
        from: "collection",
        archive: String::new(),
        steps,
        option_idx: Some(idx),
    })
}

/// The recipe of a collection. `staging` holds what was unpacked of its archive (`bundled\…`,
/// `INI Tweaks\…`, `patches\…`); `patch_files`: the files under `patches\` the archive lists.
pub fn convert(coll: &Value, meta: &Meta, staging: &Path, optional: CollectionOptional, patch_files: usize) -> Result<Converted, String> {
    let info = &coll["info"];
    let name = text(&info["name"]).unwrap_or_else(|| meta.name.clone());
    let author = text(&info["author"]).unwrap_or_else(|| meta.author.clone());
    let mods_in = coll["mods"].as_array().cloned().unwrap_or_default();
    if !coll.is_object() || !coll["mods"].is_array() {
        return Err("Архив коллекции повреждён: в collection.json нет списка модов.".into());
    }
    let mut warnings: Vec<String> = Vec::new();
    let mut c = CollectionConverted::default();

    let section = format!("Коллекция «{}»_separator", folder_name(&name, "без имени"));
    let mut taken: HashSet<String> = HashSet::from([fold_case(&section).into_owned()]);
    let bundled_dir = child_ci(staging, BUNDLED_DIR);
    let patch_files_found = patch_index(staging)?;

    // The lines, in the collection's list order (index into mods[] kept).
    struct Made {
        index: usize,
        line: ModLineJson,
        extra: Value,
    }
    let mut made: Vec<Made> = Vec::new();
    let mut files: Vec<TreeFile> = Vec::new();
    let (mut no_id, mut unknown, mut lacking) = (0, 0, 0);
    let mut adult = meta.adult;
    for (i, m) in mods_in.iter().enumerate() {
        let opt = m["optional"].as_bool().unwrap_or(false);
        if opt && optional == CollectionOptional::None {
            c.optional_left_out += 1;
            continue;
        }
        let s = &m["source"];
        let line_name = unique(folder_name(m["name"].as_str().unwrap_or(""), &format!("Мод {}", i + 1)), &mut taken);
        let kind = s["type"].as_str().unwrap_or("").to_ascii_lowercase();
        let hashes = hashes_of(m);
        // As Vortex: no policy is «exact»; «как у автора» always takes the exact file (its
        // hashes are of that file).
        let policy = match s["updatePolicy"].as_str().unwrap_or("").trim().to_ascii_lowercase().as_str() {
            "latest" if hashes.is_empty() => "latest",
            "prefer" if hashes.is_empty() => "prefer",
            _ => "exact",
        };
        adult |= s["adultContent"].as_bool().unwrap_or(false);
        let manual = |url: Option<String>| SourceJson::Manual {
            url: web_link(url.as_deref()),
            file_name: None,
            size: size(&s["fileSize"]),
            instructions: text(&s["instructions"]).or_else(|| text(&m["instructions"])),
        };
        let source = match kind.as_str() {
            "nexus" => match id(&s["modId"]) {
                Some(mod_id) => {
                    c.nexus += 1;
                    SourceJson::Nexus {
                        mod_id,
                        file_id: id(&s["fileId"]),
                        file_name: None,
                        version: text(&m["version"]),
                        size: size(&s["fileSize"]),
                        md5: lower(&s["md5"]),
                        policy,
                        found: None,
                        state: None,
                        page_name: None,
                    }
                }
                None => {
                    no_id += 1;
                    c.manual += 1;
                    manual(text(&s["url"]))
                }
            },
            "bundle" => {
                c.bundled += 1;
                let expr = s["fileExpression"].as_str().unwrap_or("").trim();
                let dir = bundled_dir
                    .as_ref()
                    .filter(|_| !expr.is_empty() && read_safe(expr))
                    .and_then(|b| child_ci(b, expr));
                let tree = match dir {
                    Some(d) => tree_files(&d, false)?,
                    None => {
                        warnings.push(format!(
                            "Файлов мода «{line_name}» в архиве коллекции нет: автор коллекции их не положил."
                        ));
                        Vec::new()
                    }
                };
                let base = bundle_path(&line_name);
                let bytes = tree.iter().map(|f| f.2).sum();
                let count = tree.len() as u64;
                files.extend(tree.into_iter().map(|(rel, abs, sz)| (format!("{base}{rel}"), abs, sz)));
                SourceJson::Bundle {
                    path: base,
                    files: count,
                    bytes,
                }
            }
            "direct" | "browse" | "manual" => {
                c.manual += 1;
                manual(text(&s["url"]))
            }
            _ => {
                unknown += 1;
                c.manual += 1;
                manual(text(&s["url"]))
            }
        };
        let fomod = fomod_of(m);
        if fomod.is_some() {
            c.fomod_choices += 1;
        }
        let (patches, lacks) = patches_of(m, m["name"].as_str().unwrap_or(""), &line_name, &patch_files_found, &mut files);
        lacking += lacks;
        made.push(Made {
            index: i,
            line: ModLineJson {
                name: line_name.clone(),
                kind: None,
                enabled: !opt,
                source: Some(source),
                fomod,
                print: None,
                patches,
                hashes,
            },
            extra: json!({
                "name": line_name,
                "index": i,
                "optional": opt,
                "type": kind,
                "updatePolicy": text(&s["updatePolicy"]),
                "phase": m["phase"].as_u64(),
                "hashes": m["hashes"].as_array().map_or(0, Vec::len),
                "patches": m["patches"].as_object().map_or(0, serde_json::Map::len),
                "fileOverrides": m["fileOverrides"].as_array().map_or(0, Vec::len),
            }),
        });
    }
    c.mods = made.len();

    // The order by before / after.
    let keys: Vec<Keys> = mods_in.iter().map(keys_of).collect();
    let pos: HashMap<usize, usize> = made.iter().enumerate().map(|(p, m)| (m.index, p)).collect();
    let mut rules: Vec<(usize, usize)> = Vec::new();
    for r in coll["modRules"].as_array().into_iter().flatten() {
        let kind = r["type"].as_str().unwrap_or("").to_ascii_lowercase();
        if kind != "before" && kind != "after" {
            continue;
        }
        let a = match_ref(&r["source"], &keys).and_then(|i| pos.get(&i).copied());
        let b = match_ref(&r["reference"], &keys).and_then(|i| pos.get(&i).copied());
        match (a, b) {
            (Some(a), Some(b)) if a != b => rules.push(if kind == "before" { (a, b) } else { (b, a) }),
            _ => c.rules_skipped += 1,
        }
    }
    let (order, cycles) = order_by_rules(made.len(), &rules);
    // Only the rules used for the order: each broken cycle dropped one.
    c.rules = rules.len().saturating_sub(cycles.len());
    c.cycles = cycles
        .into_iter()
        .map(|cy| cy.into_iter().map(|p| made[p].line.name.clone()).collect())
        .collect();

    // Plugins in the author's order.
    let mut loadorder: Vec<String> = Vec::new();
    let mut active: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for p in coll["plugins"].as_array().into_iter().flatten() {
        let Some(n) = text(&p["name"]).or_else(|| text(p)) else { continue };
        if !seen.insert(fold_case(&n).into_owned()) {
            continue;
        }
        if p["enabled"].as_bool() != Some(false) {
            active.push(n.clone());
        }
        loadorder.push(n);
    }
    c.plugins = loadorder.len();

    // INI tweaks.
    let mut tweaks: Vec<Value> = Vec::new();
    if let Some(dir) = child_ci(staging, INI_TWEAKS_DIR) {
        for (rel, abs, sz) in tree_files(&dir, false)? {
            let zip_name = format!("{INI_TWEAKS_PREFIX}{rel}");
            let optional = rel
                .rsplit('/')
                .next()
                .and_then(|n| n.get(..OPTIONAL_TWEAK.len()))
                .is_some_and(|p| p.eq_ignore_ascii_case(OPTIONAL_TWEAK));
            tweaks.push(json!({"name": rel, "path": zip_name, "optional": optional}));
            c.ini_tweaks.push(rel);
            files.push((zip_name, abs, sz));
        }
    }

    if lacking > 0 {
        warnings.push(format!(
            "В архиве коллекции нет файлов патчей: {lacking} — эти патчи при установке не применятся."
        ));
    }
    if no_id > 0 {
        warnings.push(format!(
            "Номера страницы на Nexus нет {}: {} как «скачать вручную».",
            mods_gen(no_id),
            moved_as(no_id)
        ));
    }
    if unknown > 0 {
        warnings.push(format!(
            "Источник неизвестного вида {}: {} как «скачать вручную».",
            mods_gen(unknown),
            moved_as(unknown)
        ));
    }
    if adult {
        warnings.push("В коллекции есть моды 18+.".into());
    }

    let versions: Vec<String> = info["gameVersions"]
        .as_array()
        .map(|a| a.iter().filter_map(text).collect())
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| meta.game_versions.clone());
    let mut mods: Vec<ModLineJson> = vec![ModLineJson {
        name: section,
        kind: Some("separator"),
        enabled: true,
        source: None,
        fomod: None,
        print: None,
        patches: Vec::new(),
        hashes: Vec::new(),
    }];
    let extras: Vec<Value> = order.iter().map(|&p| made[p].extra.clone()).collect();
    let mut slots: Vec<Option<Made>> = made.into_iter().map(Some).collect();
    mods.extend(order.iter().filter_map(|&p| slots[p].take()).map(|m| m.line));

    let collection = json!({
        "source": "nexus-collection",
        "name": name,
        "domain": meta.domain,
        "slug": meta.slug,
        "revision": meta.revision,
        "url": meta.url,
        "optional": match optional { CollectionOptional::None => "none", CollectionOptional::All => "all" },
        "collectionJson": COLLECTION_JSON,
        "gameVersions": versions,
        "installInstructions": text(&info["installInstructions"]),
        "iniTweaks": tweaks,
        "pluginRules": coll.get("pluginRules").cloned().unwrap_or(Value::Null),
        "collectionConfig": coll.get("collectionConfig").cloned().unwrap_or(Value::Null),
        "patchFiles": patch_files,
        "lines": extras,
    });
    let created = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let json = RecipeJson {
        format: export::FORMAT,
        schema: export::SCHEMA,
        name: name.clone(),
        author: author.clone(),
        version: meta.revision.to_string(),
        created,
        dxmod: env!("CARGO_PKG_VERSION").to_string(),
        game: GameJson {
            id: "skyrimse",
            runtime: versions.first().and_then(|v| runtime_of(Some(v))),
            needs: Vec::new(),
        },
        adult: Some(adult),
        base: None::<BaseJson>,
        profile: ProfileJson {
            name: name.clone(),
            files: Default::default(),
            settings: ProfileSettingsJson {
                // E2: the collection's profile has its own INIs (its tweaks change only them) and
                // its own saves.
                local_saves: Some(true),
                local_settings: Some(true),
                automatic_archive_invalidation: None,
            },
        },
        mod_order: "priority-ascending",
        mods,
        plugins: PluginsJson {
            loadorder,
            active,
            locked: Vec::new(),
        },
        overwrite: None,
        collection: Some(collection),
    };
    let readme = readme(&json, meta, text(&info["installInstructions"]).as_deref());
    Ok(Converted {
        json,
        files,
        readme,
        converted: c,
        warnings,
    })
}

/// A folder name from a collection that stays inside the archive's folder.
fn read_safe(expr: &str) -> bool {
    !expr.contains(['/', '\\', ':', '\0']) && expr != "." && expr != ".."
}

/// `README.txt` of a collection's recipe (Russian).
fn readme(json: &RecipeJson, meta: &Meta, instructions: Option<&str>) -> String {
    let mut s = String::new();
    s.push_str("Рецепт DXMod из коллекции Nexus\r\n===============================\r\n\r\n");
    s.push_str(&format!(
        "«{}», ревизия {}, автор {}.\r\nСтраница коллекции: {}\r\n\r\n",
        json.name,
        meta.revision,
        if json.author.is_empty() { "не указан" } else { json.author.as_str() },
        meta.url
    ));
    s.push_str(
        "DXMod перевёл список коллекции в рецепт: моды с Nexus и других сайтов внутри не лежат, их \
         скачивают по ссылкам. Внутри — только файлы, которые автор коллекции положил в неё сам, \
         и правки INI. Ставится через DXMod в новый профиль.\r\n",
    );
    if let Some(i) = instructions {
        s.push_str("\r\nУказания автора коллекции:\r\n");
        s.push_str(&i.chars().take(8000).collect::<String>().replace("\r\n", "\n").replace('\n', "\r\n"));
        s.push_str("\r\n");
    }
    s
}

/// Writes the recipe to `target` (a temp file next to it, renamed over it at the end); `original`
/// is the collection's `collection.json` as it came. Returns the file's size.
pub fn write(
    conv: &Converted,
    original: &[u8],
    target: &Path,
    cancelled: &(dyn Fn() -> bool + Sync),
    report: &dyn Fn(f64),
) -> Result<u64, String> {
    let p = export::Progress {
        cancelled,
        report: &|f, _| report(f),
    };
    p.check()?;
    let data = serde_json::to_vec_pretty(&conv.json).map_err(|e| export::zip_err("recipe.json", e))?;
    export::clean_leftovers(target);
    let tmp = export::temp_path(target);
    let file = std::fs::File::create(&tmp)
        .map_err(|e| format!("Файл рецепта не создан: {} — {e}", tmp.display()))?;
    let mut guard = TempGuard(Some(tmp.clone()));
    let mut z = zip::ZipWriter::new(BufWriter::with_capacity(1 << 20, file));
    add_bytes(&mut z, "recipe.json", &data)?;
    add_bytes(&mut z, "README.txt", conv.readme.as_bytes())?;
    add_bytes(&mut z, COLLECTION_JSON, original)?;
    let total: u64 = conv.files.iter().map(|f| f.2).sum::<u64>().max(1);
    let mut copied = 0u64;
    let on_chunk = |done: u64| report((done as f64 / total as f64).min(1.0));
    for (name, abs, sz) in &conv.files {
        add_file(&mut z, name, abs, *sz, &p, &mut copied, &on_chunk)?;
    }
    p.check()?;
    let w = z.finish().map_err(|e| export::zip_err("zip", e))?;
    let file = w.into_inner().map_err(|e| export::zip_err("zip", e.error()))?;
    file.sync_all().map_err(|e| export::zip_err("zip", e))?;
    drop(file);
    p.check()?;
    crate::timeline::store::durable_rename(&tmp, target)
        .map_err(|e| format!("Рецепт не записан: {} — {e}", target.display()))?;
    guard.0 = None;
    Ok(std::fs::metadata(target).map_or(0, |m| m.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_and_folder_names() {
        assert_eq!(mods_gen(1), "у 1 мода");
        assert_eq!(mods_gen(2), "у 2 модов");
        assert_eq!(mods_gen(11), "у 11 модов");
        assert_eq!(mods_gen(21), "у 21 мода");
        assert_eq!(folder_name("SkyUI: Core <SE>", "x"), "SkyUI_ Core _SE_");
        assert_eq!(folder_name("  ...  ", "Мод 3"), "Мод 3");
        assert_eq!(folder_name("CON", "x"), "_CON");
        assert_eq!(folder_name("Name. ", "x"), "Name");
        assert!(super::super::read::plain_name(&folder_name("a/b\\c?.", "x")));
        let mut taken = HashSet::new();
        assert_eq!(unique("A".into(), &mut taken), "A");
        assert_eq!(unique("a".into(), &mut taken), "a (2)");
        assert_eq!(unique("A".into(), &mut taken), "A (3)");
    }

    #[test]
    fn the_order_follows_the_rules_with_as_few_moves_as_possible_and_cycles_are_named() {
        // No rules: the list as it is.
        assert_eq!(order_by_rules(3, &[]), (vec![0, 1, 2], vec![]));
        // 2 above 0: one item moves (the one that must go down, next to its place).
        let (o, cy) = order_by_rules(4, &[(2, 0)]);
        assert_eq!((o, cy), (vec![1, 2, 0, 3], vec![]));
        // A cycle 0 → 1 → 2 → 0: the last rule is dropped and the cycle named.
        let (o, cy) = order_by_rules(3, &[(0, 1), (1, 2), (2, 0)]);
        assert_eq!(o, vec![0, 1, 2]);
        assert_eq!(cy, vec![vec![2, 0, 1]]);
    }

    #[test]
    fn rule_references_are_found_by_tag_md5_ids_logical_name_and_expression() {
        let mods = [
            json!({"source": {"tag": "t-a", "md5": "AA", "modId": 1, "fileId": 11, "logicalFilename": "A Main", "fileExpression": "A-1"}}),
            json!({"source": {"md5": "bb", "modId": "2", "fileId": "22", "logicalFilename": "B Main"}}),
            json!({"source": {"modId": 2, "fileId": 23, "logicalFilename": "B Extra", "fileExpression": "B-x"}}),
        ];
        let keys: Vec<Keys> = mods.iter().map(keys_of).collect();
        assert_eq!(match_ref(&json!({"tag": "t-a"}), &keys), Some(0));
        assert_eq!(match_ref(&json!({"fileMD5": "aa"}), &keys), Some(0));
        assert_eq!(match_ref(&json!({"md5Hint": "BB"}), &keys), Some(1));
        assert_eq!(match_ref(&json!({"repo": {"modId": "2", "fileId": "23"}}), &keys), Some(2));
        // The mod id alone fits two mods: not this key; the logical name tells.
        assert_eq!(match_ref(&json!({"repo": {"modId": 2}, "logicalFileName": "b main"}), &keys), Some(1));
        assert_eq!(match_ref(&json!({"fileExpression": "B-X"}), &keys), Some(2));
        // An unknown tag falls through to the next key.
        assert_eq!(match_ref(&json!({"tag": "nope", "fileMD5": "bb"}), &keys), Some(1));
        assert_eq!(match_ref(&json!({"tag": "nope"}), &keys), None);
        assert_eq!(match_ref(&json!({"repo": {"modId": 2}}), &keys), None);
    }
}
