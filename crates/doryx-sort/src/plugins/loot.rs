//! libloot session for one engine run.
//!
//! Safety: the game handle's local path (where libloadorder reads `plugins.txt`) is a scratch
//! folder under the DXMod LOOT folder, filled from the profile's list. The game folder is only
//! read. Nothing that writes a load order (`set_load_order`) or metadata (`write_*`) is
//! called. The scratch folder is removed when the session ends.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use doryx_core::text::fold_case;
use doryx_core::vfs::{profile_origins, walk_options};
use libloot::error::SortPluginsError;
use libloot::metadata::{File, PluginMetadata};
use libloot::{EdgeType, EvalMode, Game, GameType, MergeMode, Plugin};

use super::items::Items;
use super::masterlist::{find_userlist, masterlist_dir, masterlist_path, prelude_path};
use super::view::{self, PathRef, RootStats, ViewStats};
use super::{PluginsContext, warning};
use crate::{ItemKind, Relation, Severity, SortRule, SortWarning, WarningKind};

/// One LOOT session at a time per process: scratch folders are per process and libloot's
/// logging is global.
static SESSION_LOCK: Mutex<()> = Mutex::new(());

pub(crate) struct Session {
    game: Game,
    scratch: PathBuf,
    pub masterlist: bool,
    pub warnings: Vec<SortWarning>,
    pub view: Option<ViewStats>,
    /// Folded names of fully loaded plugins.
    loaded_full: HashSet<String>,
    _guard: MutexGuard<'static, ()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

/// A LOOT `after`/`req` entry between two plugins of the list (conditions not yet evaluated).
pub(crate) struct Rel {
    pub plugin: usize,
    /// `None`: not in the list.
    pub other: Option<usize>,
    pub other_name: String,
    pub req: bool,
    pub user: bool,
    pub condition: Option<String>,
    pub constraint: Option<String>,
}

pub(crate) fn lock() -> MutexGuard<'static, ()> {
    SESSION_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The scratch folder must not be (inside) the instance, the profile, the game or the
/// game's real local folder.
fn check_scratch(ctx: &PluginsContext, scratch: &Path) -> Result<(), String> {
    let game = &ctx.instance.game;
    let forbidden = [
        Some(ctx.instance.dir.as_path()),
        Some(ctx.profile.dir.as_path()),
        Some(game.path.as_path()),
        game.local_app_data_dir.as_deref(),
    ];
    let norm = |p: &Path| fold_case(&p.to_string_lossy().replace('/', "\\")).into_owned();
    let s = norm(scratch);
    for f in forbidden.into_iter().flatten() {
        let f = norm(f);
        if s == f || s.starts_with(&format!("{}\\", f.trim_end_matches('\\'))) {
            return Err(format!(
                "Папка данных LOOT «{}» лежит внутри сборки или игры — так нельзя, выберите другую",
                ctx.loot_dir.display()
            ));
        }
    }
    Ok(())
}

/// `plugins.txt` (asterisk format, Windows-1252 like libloadorder reads it) from the list.
fn plugins_txt(items: &Items, primary: &[bool]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, name) in items.names.iter().enumerate() {
        if primary[i] {
            continue;
        }
        let Some(bytes) = windows_1252(name) else { continue };
        if items.active[i] {
            out.push(b'*');
        }
        out.extend_from_slice(&bytes);
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Encodes ASCII and Latin-1 names; others cannot be referenced by the masterlist anyway.
fn windows_1252(s: &str) -> Option<Vec<u8>> {
    s.chars()
        .map(|c| match c as u32 {
            v @ (0x20..=0x7E | 0xA0..=0xFF) => Some(v as u8),
            _ => None,
        })
        .collect()
}

fn err<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

impl Session {
    /// Game handle, masterlist (+ prelude) and userlist.
    pub fn open(
        ctx: &PluginsContext,
        items: &Items,
        progress: &dyn Fn(&str),
    ) -> Result<Session, String> {
        let guard = lock();
        let scratch = masterlist_dir(ctx.loot_dir).join(format!("scratch-{}", std::process::id()));
        check_scratch(ctx, &scratch)?;
        let _ = fs::remove_dir_all(&scratch);
        let local = scratch.join("local");
        fs::create_dir_all(&local)
            .map_err(err(&format!("Не создаётся папка «{}»", local.display())))?;
        let primary: Vec<bool> = ctx.plugins.plugins.iter().map(|p| p.primary).collect();
        fs::write(local.join("plugins.txt"), plugins_txt(items, &primary))
            .map_err(err("Не записывается временный plugins.txt"))?;

        let game = Game::with_local_path(GameType::SkyrimSE, &ctx.instance.game.path, &local)
            .map_err(err("LOOT не открыл папку игры"))?;
        let mut s = Session {
            game,
            scratch,
            masterlist: false,
            warnings: Vec::new(),
            view: None,
            loaded_full: HashSet::new(),
            _guard: guard,
        };

        progress("Загрузка списка LOOT");
        let db = s.game.database();
        let mut db = db.write().map_err(err("LOOT"))?;
        let ml = masterlist_path(ctx.loot_dir);
        if ml.is_file() {
            let prelude = prelude_path(ctx.loot_dir);
            let loaded = if prelude.is_file() {
                db.load_masterlist_with_prelude(&ml, &prelude)
            } else {
                db.load_masterlist(&ml)
            };
            match loaded {
                Ok(()) => s.masterlist = true,
                Err(e) => s.warnings.push(warning(
                    WarningKind::Masterlist,
                    Severity::Error,
                    format!("Список LOOT не читается ({e}) — обновите его; правила LOOT не применены"),
                    Vec::new(),
                )),
            }
        }
        if let Some(user) = find_userlist()
            && let Err(e) = db.load_userlist(&user)
        {
            s.warnings.push(warning(
                WarningKind::Loot,
                Severity::Warning,
                format!("Userlist LOOT «{}» не читается и пропущен: {e}", user.display()),
                Vec::new(),
            ));
        }
        drop(db);
        Ok(s)
    }

    /// `after`/`req` entries (masterlist and userlist) of enabled plugins, conditions not
    /// evaluated. With `focus`, only entries touching focus items.
    pub fn relations(&self, items: &Items, focus: Option<&[bool]>) -> Vec<Rel> {
        let db = self.game.database();
        let Ok(db) = db.read() else { return Vec::new() };
        let mut out = Vec::new();
        for i in items.active_indices() {
            let name = &items.names[i];
            let ml = db
                .plugin_metadata(name, MergeMode::WithoutUserMetadata, EvalMode::DoNotEvaluate)
                .ok()
                .flatten();
            let ul = db.plugin_user_metadata(name, EvalMode::DoNotEvaluate).ok().flatten();
            for (md, user) in [(ml, false), (ul, true)] {
                let Some(md) = md else { continue };
                let files = md
                    .load_after_files()
                    .iter()
                    .map(|f| (f, false))
                    .chain(md.requirements().iter().map(|f| (f, true)));
                for (f, req) in files {
                    let other_name = f.name().as_str();
                    let other = items.find(other_name);
                    if other == Some(i) {
                        continue;
                    }
                    if let Some(focus) = focus
                        && !focus[i]
                        && !other.is_some_and(|o| focus[o])
                    {
                        continue;
                    }
                    if other.is_none_or(|o| !items.active[o]) && !req {
                        continue;
                    }
                    out.push(Rel {
                        plugin: i,
                        other,
                        other_name: other_name.to_owned(),
                        req,
                        user,
                        condition: f.condition().map(str::to_owned),
                        constraint: f.constraint().map(str::to_owned),
                    });
                }
            }
        }
        out
    }

    /// Every condition in the metadata of the given plugins (what `sort_plugins` evaluates).
    pub fn all_conditions(&self, items: &Items, plugins: &[usize]) -> Vec<String> {
        let db = self.game.database();
        let Ok(db) = db.read() else { return Vec::new() };
        let mut out = Vec::new();
        for &i in plugins {
            let name = &items.names[i];
            let ml = db
                .plugin_metadata(name, MergeMode::WithoutUserMetadata, EvalMode::DoNotEvaluate)
                .ok()
                .flatten();
            let ul = db.plugin_user_metadata(name, EvalMode::DoNotEvaluate).ok().flatten();
            for md in [ml, ul].into_iter().flatten() {
                collect_conditions(&md, &mut out);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Builds the condition view for `conditions`, points LOOT at it and loads the active
    /// plugin state.
    pub fn prepare_view(
        &mut self,
        ctx: &PluginsContext,
        conditions: &[String],
        crc_cached: &HashSet<String>,
    ) -> Result<Vec<PathRef>, String> {
        let mut refs = Vec::new();
        for c in conditions {
            view::extract(c, &mut refs);
        }
        let origins = profile_origins(ctx.instance, ctx.profile);
        let active: Vec<(String, PathBuf)> = ctx
            .plugins
            .plugins
            .iter()
            .filter(|p| p.active && p.header_error.is_none())
            .map(|p| (p.name.clone(), p.path.clone()))
            .collect();
        let v = view::build(
            &origins,
            &walk_options(ctx.instance),
            &refs,
            crc_cached,
            &active,
            &self.scratch.join("view"),
        )?;
        self.game.set_additional_data_paths(v.data_paths).map_err(err("LOOT"))?;
        self.view = Some(v.stats);
        // active()/many_active(): libloadorder reads the scratch plugins.txt and finds the
        // plugins it needs in the view (and in the game's Data).
        if let Err(e) = self.game.load_current_load_order_state() {
            self.warnings.push(warning(
                WarningKind::Loot,
                Severity::Warning,
                format!("LOOT не прочитал список включённых плагинов, условия active() считаются ложными: {e}"),
                Vec::new(),
            ));
        }
        Ok(refs)
    }

    /// Root Builder mapping of the view (see [`view::map_root`]): the conditions' `../` paths
    /// see the winning file of `roots` (highest priority first) as the game folder will after
    /// the deployment. Call after [`Session::prepare_view`], before evaluating.
    pub fn map_root(&mut self, refs: &[PathRef], roots: &[PathBuf]) -> Result<RootStats, String> {
        let stats = view::map_root(refs, roots, &self.scratch)?;
        if !stats.mapped.is_empty()
            && let Ok(mut db) = self.game.database().write()
        {
            db.clear_condition_cache();
        }
        Ok(stats)
    }

    /// Evaluates a condition; errors become a warning and count as false.
    pub fn evaluate(&mut self, condition: &str, plugin: &str) -> bool {
        let db = self.game.database();
        let r = db.read().map_err(|e| e.to_string()).and_then(|d| d.evaluate(condition).map_err(|e| e.to_string()));
        match r {
            Ok(v) => v,
            Err(e) => {
                self.warnings.push(warning(
                    WarningKind::Loot,
                    Severity::Info,
                    format!("Условие LOOT для «{plugin}» не проверено и пропущено ({condition}): {e}"),
                    vec![plugin.to_owned()],
                ));
                false
            }
        }
    }

    /// Loads plugins by the absolute path of their winning copy: headers only, or whole
    /// plugins (records for overlap detection, CRCs). Broken plugins are skipped with a
    /// warning. Progress is reported between chunks.
    pub fn load(
        &mut self,
        ctx: &PluginsContext,
        which: &[usize],
        full: bool,
        progress: &dyn Fn(usize, usize),
    ) {
        let list = &ctx.plugins.plugins;
        let mut paths: Vec<(usize, &Path)> = Vec::new();
        for &i in which {
            match &list[i].header_error {
                Some(e) => self.warnings.push(warning(
                    WarningKind::Loot,
                    Severity::Warning,
                    format!("Плагин «{}» не читается и не участвует в сортировке LOOT: {e}", list[i].name),
                    vec![list[i].name.clone()],
                )),
                None => paths.push((i, list[i].path.as_path())),
            }
        }
        let chunk = if full { 128 } else { 1024 };
        let total = paths.len();
        let mut done = 0;
        for part in paths.chunks(chunk) {
            let ps: Vec<&Path> = part.iter().map(|(_, p)| *p).collect();
            let r = if full { self.game.load_plugins(&ps) } else { self.game.load_plugin_headers(&ps) };
            if r.is_err() {
                // One bad file fails the whole call: retry one by one.
                for (i, p) in part {
                    let one = [*p];
                    let r = if full { self.game.load_plugins(&one) } else { self.game.load_plugin_headers(&one) };
                    if let Err(e) = r {
                        self.warnings.push(warning(
                            WarningKind::Loot,
                            Severity::Warning,
                            format!("LOOT не загрузил «{}», он не участвует в сортировке: {e}", list[*i].name),
                            vec![list[*i].name.clone()],
                        ));
                    }
                }
            }
            done += part.len();
            progress(done, total);
        }
        if full {
            for (i, _) in &paths {
                if self.game.plugin(&list[*i].name).is_some() {
                    self.loaded_full.insert(fold_case(&list[*i].name).into_owned());
                }
            }
        }
    }

    pub fn plugin(&self, name: &str) -> Option<Arc<Plugin>> {
        self.game.plugin(name)
    }

    /// DXMod user rules become LOOT user "load after" metadata (loot style).
    pub fn add_user_rules(&mut self, items: &Items, rules: &[SortRule]) {
        let db = self.game.database();
        let Ok(mut db) = db.write() else { return };
        for r in rules.iter().filter(|r| r.kind == ItemKind::Plugin) {
            let (Some(s), Some(t)) = (items.find(&r.subject), items.find(&r.target)) else { continue };
            if !items.active[s] || !items.active[t] || s == t {
                continue;
            }
            let (later, earlier) = match r.relation {
                Relation::Below => (s, t),
                Relation::Above => (t, s),
            };
            if items.master[later] && !items.master[earlier] {
                continue;
            }
            let name = &items.names[later];
            let md = db.plugin_user_metadata(name, EvalMode::DoNotEvaluate).ok().flatten();
            let Some(mut md) = md.or_else(|| PluginMetadata::new(name).ok()) else { continue };
            let mut files = md.load_after_files().to_vec();
            files.push(File::new(items.names[earlier].clone()));
            md.set_load_after_files(files);
            db.set_plugin_user_metadata(md);
        }
    }

    /// The full LOOT sort of `names` (current order). Returns names as LOOT spells them.
    pub fn sort(&self, names: &[&str]) -> Result<Vec<String>, String> {
        self.game.sort_plugins(names).map_err(|e| describe_sort_error(&e))
    }

    /// Evaluated LOOT metadata of enabled plugins, for explaining the LOOT order.
    pub fn evaluated(&self, items: &Items, plugins: &[usize]) -> Evaluated {
        let mut ev = Evaluated::default();
        let db = self.game.database();
        let Ok(db) = db.read() else { return ev };
        for &i in plugins {
            let name = &items.names[i];
            let ml = db.plugin_metadata(name, MergeMode::WithoutUserMetadata, EvalMode::Evaluate).ok().flatten();
            let ul = db.plugin_user_metadata(name, EvalMode::Evaluate).ok().flatten();
            let group = ul
                .as_ref()
                .and_then(|m| m.group())
                .or_else(|| ml.as_ref().and_then(|m| m.group()))
                .unwrap_or(libloot::metadata::Group::DEFAULT_NAME);
            ev.group.insert(i, group.to_owned());
            for (md, user) in [(ml, false), (ul, true)] {
                let Some(md) = md else { continue };
                let pass = |f: &File| f.constraint().is_none_or(|c| db.evaluate(c).unwrap_or(false));
                for f in md.load_after_files().iter().filter(|f| pass(f)) {
                    if let Some(o) = items.find(f.name().as_str()) {
                        ev.after.insert((i, o), user);
                    }
                }
                for f in md.requirements().iter().filter(|f| pass(f)) {
                    if let Some(o) = items.find(f.name().as_str()) {
                        ev.req.insert((i, o), user);
                    }
                }
            }
        }
        for g in db.groups(MergeMode::WithUserMetadata) {
            ev.group_after
                .insert(g.name().to_owned(), g.after_groups().to_vec());
        }
        ev
    }

    pub fn loaded_full(&self) -> &HashSet<String> {
        &self.loaded_full
    }

    /// The libloot game («Советы LOOT» read raw metadata and messages from its database).
    pub fn game(&self) -> &Game {
        &self.game
    }

    /// Test only: the naive alternative to the view (every origin as a data path), to check
    /// that both give the same condition results on a real build.
    #[cfg(test)]
    pub fn use_all_origins(&mut self, ctx: &PluginsContext) {
        let mut origins = profile_origins(ctx.instance, ctx.profile);
        origins.remove(0); // game Data is the main data path
        origins.reverse(); // highest priority first
        let paths = origins.into_iter().map(|o| o.path).collect();
        self.game.set_additional_data_paths(paths).unwrap();
        self.game.load_current_load_order_state().unwrap();
    }
}

/// Evaluated relations used to explain LOOT moves. Keys are `(plugin, other)`; the value is
/// `true` for userlist entries.
#[derive(Default)]
pub(crate) struct Evaluated {
    pub after: HashMap<(usize, usize), bool>,
    pub req: HashMap<(usize, usize), bool>,
    pub group: HashMap<usize, String>,
    pub group_after: HashMap<String, Vec<String>>,
}

impl Evaluated {
    /// Does group `later` load after group `earlier` (directly or transitively)?
    pub fn group_loads_after(&self, later: &str, earlier: &str, memo: &mut HashMap<(String, String), bool>) -> bool {
        if later == earlier {
            return false;
        }
        let key = (later.to_owned(), earlier.to_owned());
        if let Some(&v) = memo.get(&key) {
            return v;
        }
        let mut seen = HashSet::new();
        let mut stack = vec![later];
        let mut found = false;
        while let Some(g) = stack.pop() {
            if !seen.insert(g) {
                continue;
            }
            for a in self.group_after.get(g).into_iter().flatten() {
                if a == earlier {
                    found = true;
                    break;
                }
                stack.push(a);
            }
            if found {
                break;
            }
        }
        memo.insert(key, found);
        found
    }
}

fn collect_conditions(md: &PluginMetadata, out: &mut Vec<String>) {
    let files = md.load_after_files().iter().chain(md.requirements()).chain(md.incompatibilities());
    for f in files {
        out.extend(f.condition().map(str::to_owned));
        out.extend(f.constraint().map(str::to_owned));
    }
    out.extend(md.messages().iter().filter_map(|m| m.condition()).map(str::to_owned));
    out.extend(md.tags().iter().filter_map(|t| t.condition()).map(str::to_owned));
    out.extend(
        md.dirty_info()
            .iter()
            .chain(md.clean_info())
            .filter_map(|d| d.condition())
            .map(str::to_owned),
    );
}

fn edge_ru(e: EdgeType) -> &'static str {
    match e {
        EdgeType::Hardcoded => "жёсткий порядок игры",
        EdgeType::MasterFlag => "флаг мастера",
        EdgeType::Master => "мастер",
        EdgeType::MasterlistRequirement => "требование masterlist",
        EdgeType::UserRequirement => "ваше требование",
        EdgeType::MasterlistLoadAfter => "«после» из masterlist",
        EdgeType::UserLoadAfter => "ваше «после»",
        EdgeType::MasterlistGroup => "группа masterlist",
        EdgeType::UserGroup => "ваша группа",
        EdgeType::RecordOverlap => "пересечение записей",
        EdgeType::AssetOverlap => "пересечение файлов архивов",
        EdgeType::TieBreak => "текущий порядок",
        EdgeType::BlueprintMaster => "blueprint-мастер",
        _ => "правило LOOT",
    }
}

fn describe_sort_error(e: &SortPluginsError) -> String {
    match e {
        SortPluginsError::CycleFound(cycle) => {
            let path: Vec<String> = cycle
                .iter()
                .map(|v| match v.out_edge_type() {
                    Some(t) => format!("«{}» —({})→", v.name(), edge_ru(t)),
                    None => format!("«{}»", v.name()),
                })
                .collect();
            let first = cycle.first().map(|v| format!(" «{}»", v.name())).unwrap_or_default();
            format!("правила образуют цикл: {}{first}", path.join(" "))
        }
        SortPluginsError::CycleFoundInvolving(n) => format!("правила образуют цикл с участием «{n}»"),
        SortPluginsError::UndefinedGroup(g) => format!("в метаданных нет группы «{g}»"),
        other => other.to_string(),
    }
}

/// Checks that LOOT can read a downloaded masterlist + prelude. The caller holds [`lock`].
pub(crate) fn validate_metadata(dir: &Path, masterlist: &Path, prelude: &Path) -> Result<(), String> {
    let local = dir.join(format!("validate-{}", std::process::id()));
    fs::create_dir_all(&local).map_err(|e| e.to_string())?;
    let result = (|| {
        let game = Game::with_local_path(GameType::SkyrimSE, dir, &local).map_err(|e| e.to_string())?;
        let db = game.database();
        let mut db = db.write().map_err(|e| e.to_string())?;
        db.load_masterlist_with_prelude(masterlist, prelude).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_dir_all(&local);
    result
}
