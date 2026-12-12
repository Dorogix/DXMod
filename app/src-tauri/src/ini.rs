//! Вкладка «INI», stage B (design note `docs\notes\bsa-ini-design.md` §3.1, §3.5–3.7, §4.2,
//! §8–9): the game INIs of the active profile (or My Games) with the effective value of every
//! key and who decides it, the plugin INIs of the active plugins (read-only, part of the chain)
//! and every INI of the virtual Data folder; key-level edits of the profile INIs and of the VFS
//! winners of `SKSE\Plugins\**` / `MCM\Settings\*`, each a «Машина времени» event that can be
//! undone.
//!
//! - [`files`]: the list, ids (`p|…`, `g|…`, `m|<mod>|<rel>`, `o|…`, `d|…`), facts cache;
//! - [`chain`]: who decides a game setting (the SkyrimPrefs-vs-plugin-INI rule in one place);
//! - [`validate`]: advisory issues (duplicates, overrides, types, typos, archives, protected);
//! - [`write`]: refusals, `planIniEdits`, `saveIniEdits`, `undoIniEdit`;
//! - [`model`]: the contract types.
//!
//! The lossless model is `doryx_insight::ini` (also behind the old helpers `set_ini_keys`,
//! `ensure_ini_keys`, `remove_ini_keys`, `ini_values`, `ini_value`, `section_values`,
//! `set_general_flags`). Nothing here reads more than 32 MiB of one file or edits more than
//! 8 MiB; the setting names of `SkyrimSE.exe` are scanned once per exe (size + time) and cached
//! in `<data>\cache\ini\exe-names.json`.

pub mod chain;
pub mod files;
pub mod model;
pub mod validate;
pub mod write;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;
use doryx_core::{ConflictIndex, Instance, OriginKind};
use doryx_insight::ini::{IniDoc, same_value};
use doryx_insight::ini_hints::{self, Hint};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};
use crate::state::{Core, ModIds, lock};
use chain::GameInis;
use files::{Facts, Target};
use model::*;
use validate::Known;

/// The files' facts by folded path.
pub(crate) type FactsCache = Mutex<HashMap<String, Facts>>;
/// (exe path, size, time, the names it gave and the rest).
type KnownCache = (PathBuf, u64, i64, Arc<Known>);
/// One group being built: (kind, group kind, rows with their sort keys).
type GroupRows = (IniFileKind, IniGroupKind, Vec<(usize, String, bool, IniFileRow)>);

/// Search hits at most.
pub const MAX_SEARCH: u32 = 1000;
/// The whole text goes to the UI up to this size.
const MAX_TEXT: usize = 1 << 20;
/// Contents served by `getIniFile` kept for `planIniEdits` (what «yours» was based on).
const SERVED_KEPT: usize = 24;
const SERVED_MAX: usize = 2 << 20;

/// State of the tab in the core.
#[derive(Default)]
pub(crate) struct IniRuntime {
    /// Shared with «Карта клавиш» (same files, same cache).
    pub(crate) facts: FactsCache,
    /// (sha256, bytes) of documents `getIniFile` returned, newest last.
    served: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
    /// The known setting names, by (exe path, size, time).
    known: Mutex<Option<KnownCache>>,
    hints_logged: AtomicBool,
    /// One INI write at a time.
    pub(crate) write: Mutex<()>,
}

/// SHA-256 of bytes, lower-case hex (`IniDocument.sha256`).
pub fn sha256_hex(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for b in d {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// What the tab needs of the open session (taken under the session lock, used without it).
#[derive(Clone)]
pub(crate) struct Ctx {
    pub inst: Arc<Instance>,
    pub profile: String,
    pub profile_dir: PathBuf,
    pub local_settings: bool,
    /// `Documents\My Games\Skyrim Special Edition` (empty when unknown).
    pub my_games: PathBuf,
    pub game_dir: PathBuf,
    pub data_dir: PathBuf,
    pub overwrite: PathBuf,
    pub mods_dir: PathBuf,
    /// `<instance>\dxmod`.
    pub dxmod: PathBuf,
    pub index: Option<Arc<ConflictIndex>>,
    pub generation: u64,
    /// Active plugins in load order.
    pub plugins: Vec<String>,
    pub active_stems: HashSet<String>,
    /// Every mod of the profile with a folder (any state).
    pub mods: Vec<(String, PathBuf)>,
    /// Enabled mods, ascending priority.
    pub enabled: Vec<(String, PathBuf)>,
    pub ids: ModIds,
    /// The active profile is one of DXMod's test profiles (it cannot be: read-only anyway).
    pub test_profile: bool,
    pub game_writes: HashSet<(String, String)>,
}

/// The exe-names cache file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExeNames {
    size: u64,
    mtime_ms: i64,
    names: Vec<(String, String)>,
}

fn stamp(p: &Path) -> Option<(u64, i64)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    Some((m.len(), t))
}

/// The contract's hint of a dataset entry (only a checked one with a text).
fn hint_api(h: &Hint) -> Option<IniHint> {
    if !h.shown() {
        return None;
    }
    Some(IniHint {
        title: h.title.clone().unwrap_or_else(|| h.key.clone()),
        text: h.text.clone().unwrap_or_default(),
        value_type: validate::value_type(&h.key, Some(h)).map_or("string", |t| t.as_str()),
        range: h.range.map(|(min, max)| IniRange { min, max }),
        values: (!h.values.is_empty()).then(|| {
            h.values.iter().map(|(v, l)| IniHintValue { value: v.clone(), label: l.clone() }).collect()
        }),
        tags: h.tags.clone(),
        caution: h.caution.clone(),
        sources: h.sources.iter().map(|s| IniHintSource { title: s.title.clone(), url: s.url.clone() }).collect(),
        checked_on: h.checked_on.clone().unwrap_or_default(),
    })
}

/// The checked entry of a key (`None` for an unchecked or absent one).
pub(crate) fn hint_of(section: &str, key: &str) -> Option<&'static Hint> {
    ini_hints::hints().get(section, key).filter(|h| h.checked_on.is_some())
}

/// The default of a game key: the game's own file, else a checked hint.
pub(crate) fn default_of(g: &GameInis, section: &str, key: &str) -> Option<IniDefault> {
    if let Some((value, label)) = g.default_of(section, key) {
        let file = Path::new(&label).file_name().map_or(label.clone(), |n| n.to_string_lossy().into_owned());
        return Some(IniDefault { value, source: file });
    }
    hint_of(section, key)
        .and_then(|h| h.default.clone())
        .map(|value| IniDefault { value, source: "проверенная подсказка".into() })
}

/// Folded names of the archives at the Data root (`.bsa` / `.ba2`).
fn root_archives(index: &ConflictIndex) -> HashSet<String> {
    index
        .root_files()
        .into_iter()
        .map(|r| fold_case(&r.name).into_owned())
        .filter(|n| n.ends_with(".bsa") || n.ends_with(".ba2"))
        .collect()
}

/// Who overrides this copy (`None`: it is the one in use, or not a Data file).
pub(crate) fn overridden_by(ctx: &Ctx, t: &Target) -> Option<String> {
    let ix = ctx.index.as_ref()?;
    if !matches!(t.scope, IniScope::Mod | IniScope::Overwrite | IniScope::GameData) {
        return None;
    }
    let providers = ix.providers(&t.rel)?;
    let &w = providers.last()?;
    let o = ix.origins().get(w as usize)?;
    let same = match t.scope {
        IniScope::Mod => o.kind == OriginKind::Mod && t.mod_name.as_deref().is_some_and(|m| doryx_core::text::eq_fold(m, &o.name)),
        IniScope::Overwrite => o.kind == OriginKind::Overwrite,
        _ => o.kind == OriginKind::GameData,
    };
    // A copy the index does not know (a disabled mod): it is not in use either.
    let listed = providers.iter().any(|&p| {
        ix.origins().get(p as usize).is_some_and(|x| match t.scope {
            IniScope::Mod => x.kind == OriginKind::Mod && t.mod_name.as_deref().is_some_and(|m| doryx_core::text::eq_fold(m, &x.name)),
            IniScope::Overwrite => x.kind == OriginKind::Overwrite,
            _ => x.kind == OriginKind::GameData,
        })
    });
    if same {
        None
    } else if !listed {
        Some(match t.mod_name.as_deref() {
            Some(m) => format!("{} (мод «{m}» выключен)", display_origin(o)),
            None => display_origin(o),
        })
    } else {
        Some(display_origin(o))
    }
}

fn display_origin(o: &doryx_core::vfs::Origin) -> String {
    match o.kind {
        OriginKind::Overwrite => "Overwrite".into(),
        OriginKind::GameData => "Файлы игры (Data)".into(),
        OriginKind::Mod => o.name.clone(),
    }
}

impl Core {
    /// The session facts the tab needs (waits up to 10 s for a fresh conflict index; after that
    /// the last one, or none, is used).
    pub(crate) fn ini_ctx(&self) -> AppResult<Ctx> {
        let start = Instant::now();
        loop {
            let got = self.with_session(|s| {
                let fresh = s.index.is_some() && s.index_generation == s.generation;
                if !fresh && start.elapsed() < Duration::from_secs(10) {
                    return Ok(None);
                }
                let local_settings = s.profile.settings.local_settings == Some(true);
                let my_games = s.user_dirs(self.user_dirs.as_ref()).map(|u| u.my_games).unwrap_or_default();
                let plugins: Vec<String> = s
                    .plugins
                    .plugins
                    .iter()
                    .filter(|p| p.active || p.force_loaded)
                    .map(|p| p.name.clone())
                    .collect();
                let dxmod = crate::recovery::instance_data_dir(&s.instance);
                Ok(Some(Ctx {
                    profile: s.profile.name.clone(),
                    profile_dir: s.profile.dir.clone(),
                    local_settings,
                    my_games,
                    game_dir: s.instance.game.path.clone(),
                    data_dir: s.instance.game.data_dir.clone(),
                    overwrite: s.instance.paths.overwrite.clone(),
                    mods_dir: s.instance.paths.mods.clone(),
                    game_writes: files::game_writes(&dxmod),
                    dxmod,
                    index: s.index.clone(),
                    generation: s.index_generation,
                    active_stems: files::active_stems(&plugins),
                    plugins,
                    mods: s.profile.mods.iter().filter_map(|m| m.path.clone().map(|p| (m.name.clone(), p))).collect(),
                    enabled: s
                        .profile
                        .enabled_mod_folders()
                        .filter_map(|m| m.path.clone().map(|p| (m.name.clone(), p)))
                        .collect(),
                    ids: s.ids.clone(),
                    test_profile: crate::state::is_test_profile(&s.profile.name),
                    inst: s.instance.clone(),
                }))
            })?;
            match got {
                Some(c) => return Ok(c),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    /// The setting names the game knows (exe scan cached per exe, defaults, presets, hints).
    pub(crate) fn ini_known(&self, ctx: &Ctx, g: &GameInis) -> Arc<Known> {
        let hints = ini_hints::hints();
        if !self.ini.hints_logged.swap(true, Ordering::SeqCst) {
            if let Some(e) = &hints.error {
                self.log(&format!("ini hints: {e}"));
            }
            for r in &hints.rejected {
                self.log(&format!("ini hints: entry ignored: {r}"));
            }
            self.log(&format!("ini hints: {} entries, {} shown", hints.keys.len(), hints.shown()));
        }
        let exe = crate::launch::find_file_ci(&ctx.game_dir, "SkyrimSE.exe").unwrap_or_else(|| ctx.game_dir.join("SkyrimSE.exe"));
        let st = stamp(&exe);
        if let Some((p, size, t, k)) = lock(&self.ini.known).as_ref()
            && *p == exe
            && Some((*size, *t)) == st
        {
            return k.clone();
        }
        let names = st.map(|(size, t)| self.exe_names(&exe, size, t)).unwrap_or_default();
        let known = Arc::new(Known::build(&names, g, hints));
        if let Some((size, t)) = st {
            *lock(&self.ini.known) = Some((exe, size, t, known.clone()));
        }
        known
    }

    /// The setting names of an exe: from `<data>\cache\ini\exe-names.json` when it matches,
    /// else a scan (cached).
    fn exe_names(&self, exe: &Path, size: u64, mtime_ms: i64) -> Vec<(String, String)> {
        let cache = self.paths.data_dir.join("cache").join("ini").join("exe-names.json");
        if let Ok(d) = std::fs::read(&cache)
            && let Ok(c) = serde_json::from_slice::<ExeNames>(&d)
            && c.size == size
            && c.mtime_ms == mtime_ms
        {
            return c.names;
        }
        // The real exe is 37 MB; anything far bigger is not the game.
        if size > 512 << 20 {
            return Vec::new();
        }
        let t = Instant::now();
        let Ok(data) = std::fs::read(exe) else { return Vec::new() };
        let names = doryx_insight::ini_keys::game_setting_names(&data);
        self.log(&format!("ini: {} setting names in {} ({} ms)", names.len(), exe.display(), t.elapsed().as_millis()));
        let c = ExeNames { size, mtime_ms, names };
        if let Some(dir) = cache.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec(&c) {
            let _ = crate::timeline::store::write_durable(&cache, &bytes);
        }
        c.names
    }

    /// `listIniFiles`.
    pub fn list_ini_files(&self) -> AppResult<IniFileGroups> {
        self.wait_ready();
        let ctx = self.ini_ctx()?;
        let g = GameInis::load(&ctx);
        let known = self.ini_known(&ctx, &g);
        let archives = ctx.index.as_deref().map(root_archives);
        let mut profile_rows = Vec::new();
        for t in files::game_files(&ctx) {
            let f = files::facts(&self.ini.facts, &t.path, None);
            let issues = g.file(t.kind).map_or(0, |gf| {
                let check = validate::GameCheck { kind: t.kind, g: &g, known: &known, archives: archives.as_ref() };
                gf.doc
                    .entries()
                    .iter()
                    .map(|e| validate::game_issues(&check, e, e.section.as_deref().and_then(|s| hint_of(s, &e.key))).len() as u32)
                    .sum()
            });
            profile_rows.push(files::row(&t, None, f.as_ref(), &ctx, issues));
        }
        let mut groups = vec![IniGroup {
            title: if ctx.local_settings {
                format!("Профиль «{}» — свои INI (LocalSettings)", ctx.profile)
            } else {
                "INI в «Документах» — общие для всех профилей без своих INI".into()
            },
            kind: IniGroupKind::Profile,
            files: profile_rows,
        }];
        if let Some(ix) = &ctx.index {
            let listed = files::data_inis(&ctx, ix);
            let facts = files::facts_many(&self.ini.facts, &listed);
            let order: HashMap<String, usize> = ctx
                .plugins
                .iter()
                .enumerate()
                .filter_map(|(i, p)| Path::new(p).file_stem().map(|s| (fold_case(&s.to_string_lossy()).into_owned(), i)))
                .collect();
            let mut by_kind: Vec<GroupRows> = [
                (IniFileKind::PluginIni, IniGroupKind::PluginIni),
                (IniFileKind::Skse, IniGroupKind::Skse),
                (IniFileKind::Mcm, IniGroupKind::Mcm),
                (IniFileKind::Distributor, IniGroupKind::Distributor),
                (IniFileKind::Enb, IniGroupKind::Enb),
                (IniFileKind::Other, IniGroupKind::Other),
            ]
            .into_iter()
            .map(|(k, gk)| (k, gk, Vec::new()))
            .collect();
            for (l, f) in listed.iter().zip(&facts) {
                let r = files::row(&l.target, l.overridden_by.clone(), f.as_ref(), &ctx, 0);
                let pos = Path::new(&l.target.rel)
                    .file_stem()
                    .and_then(|s| order.get(fold_case(&s.to_string_lossy()).as_ref()).copied())
                    .unwrap_or(usize::MAX);
                if let Some(slot) = by_kind.iter_mut().find(|(k, _, _)| *k == l.target.kind) {
                    slot.2.push((pos, fold_case(&l.target.rel).into_owned(), l.overridden_by.is_some(), r));
                }
            }
            for (kind, gk, mut rows) in by_kind {
                if rows.is_empty() {
                    continue;
                }
                if kind == IniFileKind::PluginIni {
                    rows.sort_by(|a, b| (a.0, &a.1, a.2).cmp(&(b.0, &b.1, b.2)));
                } else {
                    rows.sort_by(|a, b| (&a.1, a.2).cmp(&(&b.1, b.2)));
                }
                groups.push(IniGroup {
                    title: files::group_title(kind).into(),
                    kind: gk,
                    files: rows.into_iter().map(|r| r.3).collect(),
                });
            }
        }
        Ok(IniFileGroups { generation: ctx.generation, profile: ctx.profile.clone(), local_settings: ctx.local_settings, groups })
    }

    /// `getIniFile`.
    pub fn get_ini_file(&self, file_id: &str) -> AppResult<IniDocument> {
        self.wait_ready();
        let ctx = self.ini_ctx()?;
        let t = files::resolve(&ctx, file_id)?;
        self.ini_document(&ctx, &t)
    }

    /// The document of a target.
    pub(crate) fn ini_document(&self, ctx: &Ctx, t: &Target) -> AppResult<IniDocument> {
        let data = write::read_existing(&t.path)?;
        let g = GameInis::load(ctx);
        let known = self.ini_known(ctx, &g);
        let doc = IniDoc::parse(&data);
        let sha = sha256_hex(&data);
        let st = stamp(&t.path).unwrap_or((data.len() as u64, 0));
        let mut facts = files::facts_of(&data, st.0, st.1);
        if let Ok(s) = doryx_dedup::fsops::stat(&t.path) {
            facts.linked = s.nlink > 1;
            facts.ro_attr = s.attrs & doryx_dedup::fsops::ATTR_READONLY != 0;
        }
        lock(&self.ini.facts).insert(fold_case(&t.path.to_string_lossy()).into_owned(), facts.clone());
        let archives = ctx.index.as_deref().map(root_archives);
        let check = validate::GameCheck { kind: t.kind, g: &g, known: &known, archives: archives.as_ref() };
        let plugin_index = g.plugins.iter().position(|p| crate::launch::same_dir(&p.path, &t.path));
        // «Карта клавиш»: keys of this file the last built map knows (never built here).
        let key_ids = self.keymap_ids_of_file(&t.id);
        let mut entries = Vec::new();
        for e in doc.entries() {
            let section = e.section.clone().unwrap_or_default();
            let gameish = (t.kind.is_game() || t.kind == IniFileKind::PluginIni) && e.section.is_some();
            let hint_rec = if gameish { hint_of(&section, &e.key) } else { None };
            let known_key = gameish
                && (t.kind.is_game()
                    || known.knows(&section, &e.key)
                    || g.files.iter().any(|f| g.file_value(f.kind, &section, &e.key).is_some()));
            let effective = if known_key { g.chain(&section, &e.key).and_then(|c| c.to_api()) } else { None };
            let default = if known_key { default_of(&g, &section, &e.key) } else { None };
            let issues = match (t.kind, plugin_index) {
                (k, _) if k.is_game() => validate::game_issues(&check, &e, hint_rec),
                (IniFileKind::PluginIni, Some(i)) => validate::plugin_issues(&g, i, &e),
                _ => validate::mod_issues(&e),
            };
            let key_binding_id = key_ids
                .as_ref()
                .and_then(|m| m.get(&(fold_case(&section).into_owned(), fold_case(&e.key).into_owned())).cloned());
            entries.push(IniEntry {
                key_binding_id,
                differs_from_default: default.as_ref().map(|d| !same_value(&d.value, &e.value)),
                hint: hint_rec.and_then(hint_api),
                protected: (t.kind.is_game() && validate::protected(&section, &e.key).is_some())
                    .then(|| validate::PROTECTED_TEXT.to_string()),
                author_comment: if t.kind.is_game() { None } else { e.author_comment.clone() },
                line: e.line as u32 + 1,
                occurrences: e.occurrences() as u32,
                inline_comment: e.inline_comment.clone(),
                value: e.value.clone(),
                key: e.key.clone(),
                section,
                effective,
                default,
                issues,
            });
        }
        let issues: u32 = entries.iter().map(|e| e.issues.len() as u32).sum();
        let file = files::row(t, overridden_by(ctx, t), Some(&facts), ctx, issues);
        let sections = doc
            .sections()
            .into_iter()
            .map(|s| IniSectionRow {
                name: s.name.unwrap_or_default(),
                line: s.lines.first().map_or(0, |l| *l as u32 + 1),
                keys: s.keys as u32,
                duplicate: s.lines.len() > 1,
            })
            .collect();
        if data.len() <= SERVED_MAX {
            let mut served = lock(&self.ini.served);
            if !served.iter().any(|(s, _)| *s == sha) {
                served.push_back((sha.clone(), Arc::new(data.clone())));
                while served.len() > SERVED_KEPT {
                    served.pop_front();
                }
            }
        }
        Ok(IniDocument {
            file,
            sha256: sha,
            sections,
            entries,
            text: (data.len() <= MAX_TEXT).then(|| doc.full_text()),
        })
    }

    /// The bytes a `getIniFile` of this hash returned (for «theirs / yours»).
    pub(crate) fn ini_served(&self, sha: &str) -> Option<Arc<Vec<u8>>> {
        lock(&self.ini.served).iter().find(|(s, _)| s.eq_ignore_ascii_case(sha)).map(|(_, d)| d.clone())
    }

    /// `searchIni`: keys (and values) of the listed files, in-use copies only; `kinds` filter.
    pub fn search_ini(&self, query: &str, opts: &IniSearchOptions) -> AppResult<Vec<IniSearchHit>> {
        self.wait_ready();
        let q = fold_case(query.trim()).into_owned();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let limit = (if opts.limit == 0 { 200 } else { opts.limit }).min(MAX_SEARCH) as usize;
        let ctx = self.ini_ctx()?;
        let wanted = |k: IniFileKind| opts.kinds.as_ref().is_none_or(|ks| ks.contains(&k));
        let mut targets: Vec<files::Listed> =
            files::game_files(&ctx).into_iter().map(|t| files::Listed { target: t, overridden_by: None, stamp: None }).collect();
        if let Some(ix) = &ctx.index {
            targets.extend(files::data_inis(&ctx, ix).into_iter().filter(|l| l.overridden_by.is_none()));
        }
        targets.retain(|l| wanted(l.target.kind));
        let facts = files::facts_many(&self.ini.facts, &targets);
        let mut out = Vec::new();
        'files: for (l, f) in targets.iter().zip(&facts) {
            let Some(f) = f else { continue };
            for (s, k, v) in f.entries.iter() {
                let hit = fold_case(k).contains(&q) || fold_case(v).contains(&q) || fold_case(&format!("[{s}] {k}")).contains(&q);
                if hit {
                    out.push(IniSearchHit { file_id: l.target.id.clone(), section: s.clone(), key: k.clone(), value: v.clone() });
                    if out.len() >= limit {
                        break 'files;
                    }
                }
            }
        }
        Ok(out)
    }

    /// `compareIniPreset`: the launcher preset's keys with the profile's SkyrimPrefs.ini value
    /// (`current`) and the value the game uses (`effective`).
    pub fn compare_ini_preset(&self, preset: IniPreset) -> AppResult<IniPresetDiff> {
        self.wait_ready();
        let ctx = self.ini_ctx()?;
        let g = GameInis::load(&ctx);
        let doc = g
            .presets
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(preset.file()))
            .map(|(_, d)| d)
            .ok_or_else(|| AppError::new(format!("В папке игры нет файла пресета {} — сравнить не с чем.", preset.file())))?;
        let rows = doc
            .entries()
            .into_iter()
            .filter_map(|e| {
                let section = e.section?;
                Some(IniPresetRow {
                    current: g.file_value(IniFileKind::Prefs, &section, &e.key),
                    effective: g.chain(&section, &e.key).and_then(|c| c.value().map(str::to_string)),
                    preset: e.value,
                    key: e.key,
                    section,
                })
            })
            .collect();
        Ok(IniPresetDiff { preset, rows })
    }

    /// `openIniExternally`: Explorer with the file selected.
    pub fn open_ini_externally(&self, file_id: &str) -> AppResult<()> {
        self.wait_ready();
        let ctx = self.ini_ctx()?;
        let t = files::resolve(&ctx, file_id)?;
        if !t.path.is_file() {
            return Err(AppError::new(format!("Файла больше нет: {}", t.path.display())));
        }
        crate::archives::reveal(self, &t.path)
    }
}
