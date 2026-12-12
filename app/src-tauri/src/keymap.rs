//! «Карта клавиш», stage A (design note `docs\notes\keymap-design.md` §3–§4, §16): every key
//! binding DXMod can see for the active profile — the game's `controlmap.txt` (the VFS winner,
//! loose or in a loaded archive, or `<My Games>\ControlMap_Custom.txt`), MCM Helper keymaps
//! (config + user file + global `keybinds.json`), the keys of SKSE plugins described by the
//! checked schema (INI / JSON / TOML), «возможно» candidates (a name rule; off the keyboard until
//! the owner confirms one) and the mods whose keys DXMod cannot see (classic SkyUI MCM menus,
//! `RegisterForKey` scripts — from the preflight scan's per-mod script flags, no extra walk).
//! Conflicts by chord, context and «active» (`doryx_insight::keymap`), keys missing on a
//! standard keyboard, free keys.
//!
//! Rebinding writes only INI-held keys (SKSE INIs with a schema entry, existing MCM Helper user
//! files on the VFS winner, sectionless mod INI keys, confirmed candidates) through the INI
//! tab's writer — same lock, refusals, `INI_CHANGED`, «Машина времени» `ini` event (titled
//! «Клавиша «…» (…): F1 → F6») and undo. JSON / TOML keys, `keybinds.json`, missing MCM Helper
//! user files and the game's controls are read-only in stage A.
//!
//! - [`collect`]: building the map; [`write`]: `planRebind` / `rebindKey`;
//! - [`store`]: `<instance>\dxmod\keymap.json` (ignored conflicts, confirmed candidates);
//! - [`model`]: the contract types.
//!
//! The built map is cached (session, index generation, `keymap.json`, preflight flags, the files
//! read by stamp) and rebuilt on a worker after an index build, a preflight scan and DXMod's own
//! INI writes; each rebuild sends the `keymap` event.

pub mod collect;
pub mod model;
pub mod store;
pub mod write;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doryx_core::text::fold_case;
use doryx_insight::keymap_schema::{self, Schema};
use doryx_insight::keys::Device;

use crate::error::{AppError, AppResult};
use crate::ini::Ctx;
use crate::ini::model::IniScope;
use crate::state::{Core, lock};
use collect::{Built, Input, ReadCache};
use model::*;

/// The `keymap` event (`KeyMap`).
pub const EV_KEYMAP: &str = "keymap";
/// The preflight item of key conflicts.
pub const PREFLIGHT_ID: &str = "keymap-conflicts";

/// Script flags of the last preflight scan by folded mod folder.
type Flags = Arc<HashMap<String, Vec<(String, u8)>>>;

/// State of the key map in the core.
#[derive(Default)]
pub(crate) struct KeymapRuntime {
    pub(crate) built: Mutex<Option<Arc<Built>>>,
    generation: AtomicU64,
    /// Bumped after each preflight scan (its script flags changed).
    flags_epoch: AtomicU64,
    /// (epoch, instance folder, flags) loaded for that epoch.
    flags: Mutex<Option<(u64, PathBuf, Option<Flags>)>>,
    reads: ReadCache,
    /// The rebuild worker: (running, wanted).
    worker: Mutex<(bool, bool)>,
    /// One build at a time.
    building: Mutex<()>,
    /// A schema used instead of the embedded one (tests and the real-build report).
    pub(crate) schema_override: Mutex<Option<Arc<Schema>>>,
}

fn test_profile_error() -> AppError {
    AppError::new("Открыт служебный профиль DXMod («Охотник» или «Примерочная») — карту клавиш для него DXMod не строит.")
}

impl Core {
    /// The preflight script flags (cached per scan).
    fn keymap_flags(&self, ctx: &Ctx) -> (u64, Option<Flags>) {
        let epoch = self.keymap.flags_epoch.load(Ordering::SeqCst);
        if let Some((e, inst, f)) = lock(&self.keymap.flags).as_ref()
            && *e == epoch
            && crate::launch::same_dir(inst, &ctx.inst.dir)
        {
            return (epoch, f.clone());
        }
        let f = crate::preflight::scan::keymap_script_flags(self, &self.paths.data_dir, &ctx.inst.dir).map(Arc::new);
        *lock(&self.keymap.flags) = Some((epoch, ctx.inst.dir.clone(), f.clone()));
        (epoch, f)
    }

    /// The «Виртуальный Data» tree of this index with its archive layer.
    fn keymap_tree(&self, ctx: &Ctx) -> Option<Arc<crate::vdata::tree::VTree>> {
        let ix = ctx.index.as_ref()?;
        lock(&self.vdata.tree).clone().filter(|t| t.archives_ready && Arc::ptr_eq(&t.index, ix))
    }

    /// The built map of the current session (reused while nothing it read changed).
    pub(crate) fn keymap_built(&self, force: bool) -> AppResult<Arc<Built>> {
        let ctx = self.ini_ctx()?;
        if ctx.test_profile {
            return Err(test_profile_error());
        }
        let session = self.with_session(|s| Ok(s.id))?;
        let _one = lock(&self.keymap.building);
        let store = match store::load(&ctx.dxmod) {
            Ok(s) => s,
            Err(e) => {
                self.log(&format!("keymap: {e} — read as empty"));
                store::Store::default()
            }
        };
        let (epoch, flags) = self.keymap_flags(&ctx);
        let tree = self.keymap_tree(&ctx);
        let over = lock(&self.keymap.schema_override).clone();
        let schema: &Schema = over.as_deref().unwrap_or_else(|| keymap_schema::schema());
        let input = Input {
            core: self,
            ctx: &ctx,
            schema,
            store: &store,
            flags: flags.as_deref(),
            tree: tree.as_deref(),
            cache: &self.keymap.reads,
        };
        if !force
            && let Some(b) = lock(&self.keymap.built).clone()
            && b.session == session
            && b.index_generation == ctx.generation
            && b.inputs == collect::inputs_of(&input, epoch)
            && b.stamps.iter().all(|(p, st)| collect::file_stamp(p) == *st)
        {
            return Ok(b);
        }
        let generation = self.keymap.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let t = Instant::now();
        let built = Arc::new(collect::build(&input, session, generation, epoch));
        let s = &built.map.stats;
        self.log(&format!(
            "keymap: generation {generation}, {} bindings ({} of mods from {} owners), {} possible, {} conflicts / {} overlaps, {} invisible, game «{}», {} ms",
            built.map.bindings.len(),
            s.bindings,
            s.mods,
            built.map.possible.len(),
            s.conflicts,
            s.overlaps,
            s.invisible_mods,
            built.map.game.source,
            t.elapsed().as_millis()
        ));
        let phases: Vec<String> = built.timings.iter().map(|(n, ms)| format!("{n} {ms:.0}")).collect();
        self.log(&format!(
            "keymap: game file {} contexts / {} events; phases (ms): {}",
            built.game_parse.0,
            built.game_parse.1,
            phases.join(", ")
        ));
        *lock(&self.keymap.built) = Some(built.clone());
        Ok(built)
    }

    /// The map as the UI gets it: the INI writer's current refusals applied, `building`.
    pub(crate) fn keymap_view(&self, b: &Built) -> AppResult<KeyMap> {
        let ctx = self.ini_ctx()?;
        let mut map = b.map.clone();
        let mut refusal: HashMap<IniScope, Option<String>> = HashMap::new();
        for kb in map.bindings.iter_mut().filter(|x| x.editable) {
            let Some(spec) = b.specs.get(&kb.id) else { continue };
            let r = refusal.entry(spec.scope).or_insert_with(|| self.ini_write_refusal(&ctx, spec.scope)).clone();
            if let Some(r) = r {
                kb.editable = false;
                kb.read_only_reason = Some(r);
            }
        }
        map.building = self.preflight_scanning()
            || !self.wait_vdata(Duration::ZERO)
            || (!b.flags_known && self.preflight_auto())
            || (!b.inputs.tree && lock(&self.vdata.tree).as_ref().is_none_or(|t| !t.archives_ready));
        Ok(map)
    }

    /// `getKeyMap`.
    pub fn get_key_map(&self) -> AppResult<KeyMap> {
        self.wait_ready();
        // The archive layer decides archived scripts and the game's controlmap: a short wait.
        self.wait_vdata(Duration::from_secs(20));
        let b = self.keymap_built(false)?;
        self.keymap_view(&b)
    }

    /// Rebuilds the map on the worker and sends `keymap` (after an index build, a preflight
    /// scan, DXMod's INI writes). Never blocks.
    pub(crate) fn keymap_request_rebuild(&self) {
        {
            let mut w = lock(&self.keymap.worker);
            w.1 = true;
            if w.0 {
                return;
            }
            w.0 = true;
        }
        let Some(core) = self.me.upgrade() else {
            lock(&self.keymap.worker).0 = false;
            return;
        };
        let spawned = std::thread::Builder::new().name("dxmod-keymap".into()).spawn(move || {
            loop {
                {
                    let mut w = lock(&core.keymap.worker);
                    if !w.1 {
                        w.0 = false;
                        return;
                    }
                    w.1 = false;
                }
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if core.with_session(|s| Ok(crate::state::is_test_profile(&s.profile.name))).unwrap_or(true) {
                        return;
                    }
                    match core.keymap_built(false).and_then(|b| core.keymap_view(&b)) {
                        Ok(map) => core.events.emit(EV_KEYMAP, serde_json::to_value(&map).unwrap_or_default()),
                        Err(e) => core.log(&format!("keymap: rebuild failed: {e}")),
                    }
                }));
                if r.is_err() {
                    core.log("keymap: rebuild panicked");
                }
            }
        });
        if spawned.is_err() {
            lock(&self.keymap.worker).0 = false;
        }
    }

    /// The preflight scan finished: its script flags may have changed.
    pub(crate) fn keymap_after_scan(&self) {
        self.keymap.flags_epoch.fetch_add(1, Ordering::SeqCst);
        self.keymap_request_rebuild();
    }

    /// Waits until no rebuild runs or waits (tests).
    pub fn wait_keymap(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            let w = *lock(&self.keymap.worker);
            if !w.0 && !w.1 {
                return true;
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Uses `schema` instead of the embedded one (tests, the real-build report).
    pub fn set_keymap_schema(&self, schema: Option<Schema>) {
        *lock(&self.keymap.schema_override) = schema.map(Arc::new);
        *lock(&self.keymap.built) = None;
    }

    /// The bindings the last built map knows in an INI file: (folded section, folded key) →
    /// binding id (never builds; the INI tab's `keyBindingId`).
    pub(crate) fn keymap_ids_of_file(&self, file_id: &str) -> Option<HashMap<(String, String), String>> {
        let b = lock(&self.keymap.built).clone()?;
        let session = self.with_session(|s| Ok(s.id)).ok()?;
        if b.session != session {
            return None;
        }
        b.by_file.get(fold_case(file_id).as_ref()).cloned()
    }

    /// The preflight info item «Конфликты клавиш: N» from the last built map (never builds).
    pub(crate) fn keymap_preflight(&self) -> Option<crate::preflight::Check> {
        let b = lock(&self.keymap.built).clone()?;
        let session = self.with_session(|s| Ok(s.id)).ok()?;
        if b.session != session {
            return None;
        }
        let list: Vec<&KeyConflict> =
            b.map.conflicts.iter().filter(|c| c.severity == KeyConflictSeverity::Conflict && !c.ignored).collect();
        if list.is_empty() {
            return None;
        }
        let items = list
            .iter()
            .map(|c| {
                let names: Vec<String> = c
                    .bindings
                    .iter()
                    .filter_map(|id| b.map.bindings.iter().find(|x| &x.id == id))
                    .map(|x| format!("{} ({})", x.action, x.owner))
                    .collect();
                crate::preflight::item(
                    c.chord.to_chord().map(|x| x.label()).unwrap_or_default(),
                    None,
                    None,
                    Some(names.join(", ")),
                )
            })
            .collect();
        Some(
            crate::preflight::Check::new(
                PREFLIGHT_ID,
                crate::preflight::category::INI,
                "info",
                format!("Конфликты клавиш: {}", list.len()),
                "Одна клавиша назначена сразу нескольким действиям (модам) в одном режиме игры (из тех, что DXMod видит). Откройте «Карту клавиш», чтобы переназначить лишние или отметить «Это задумано».",
            )
            .items(items),
        )
    }

    /// `suggestFreeKeys`: free keys near the binding's key, in its contexts.
    pub fn suggest_free_keys(&self, binding_id: &str, opts: &KeySuggestOptions) -> AppResult<Vec<KeyChord>> {
        self.wait_ready();
        let b = self.keymap_built(false)?;
        let kb = b.binding(binding_id).ok_or_else(write::stale)?;
        let current = kb.chords.first().and_then(KeyChord::to_chord);
        let device = current.and_then(|c| c.device()).unwrap_or(Device::Keyboard);
        let limit = if opts.limit == 0 { 8 } else { opts.limit.min(64) } as usize;
        Ok(doryx_insight::keymap::free_keys(&b.engine, &kb.id, current, &kb.contexts, device, opts.tkl, limit)
            .into_iter()
            .filter_map(KeyChord::of)
            .collect())
    }

    /// `setKeyConflictIgnored`: «Это задумано — не показывать» (or show again).
    pub fn set_key_conflict_ignored(&self, conflict_id: &str, ignored: bool) -> AppResult<()> {
        self.wait_ready();
        let ctx = self.ini_ctx()?;
        if ctx.test_profile {
            return Err(test_profile_error());
        }
        let id = conflict_id.trim();
        if id.is_empty() || id.len() > 64 {
            return Err(AppError::new("Конфликт не найден — карта обновилась."));
        }
        let mut s = store::load(&ctx.dxmod).map_err(|e| AppError::new(format!("Файл keymap.json не читается: {e}")))?;
        let changed = if ignored { s.ignored.insert(id.to_string()) } else { s.ignored.remove(id) };
        if changed {
            store::save(&ctx.dxmod, &s).map_err(|e| AppError::new(format!("Не удалось сохранить keymap.json: {e}")))?;
        }
        // The cached map with the new flags (no rebuild for a flag).
        let next = {
            let mut g = lock(&self.keymap.built);
            if let Some(b) = g.as_ref() {
                let mut nb = (**b).clone();
                for c in nb.map.conflicts.iter_mut() {
                    c.ignored = s.ignored.contains(&c.id);
                }
                nb.map.stats.conflicts =
                    nb.map.conflicts.iter().filter(|c| c.severity == KeyConflictSeverity::Conflict && !c.ignored).count() as u32;
                nb.map.stats.overlaps =
                    nb.map.conflicts.iter().filter(|c| c.severity == KeyConflictSeverity::Overlap && !c.ignored).count() as u32;
                nb.inputs.store = store::stamp(&ctx.dxmod);
                let nb = Arc::new(nb);
                *g = Some(nb.clone());
                Some(nb)
            } else {
                None
            }
        };
        if let Some(b) = next
            && let Ok(map) = self.keymap_view(&b)
        {
            self.events.emit(EV_KEYMAP, serde_json::to_value(&map).unwrap_or_default());
        }
        Ok(())
    }

    /// `confirmPossibleKey`: a «возможно» candidate is a key in that system (`dik` / `vk`), or
    /// (`None`) not a key. Stored per build; the map is rebuilt.
    pub fn confirm_possible_key(&self, binding_id: &str, code_system: Option<&str>) -> AppResult<KeyMap> {
        self.wait_ready();
        let ctx = self.ini_ctx()?;
        if ctx.test_profile {
            return Err(test_profile_error());
        }
        let sys = match code_system.map(|s| s.trim().to_ascii_lowercase()) {
            None => None,
            Some(s) if s == "dik" || s == "vk" => Some(s),
            Some(s) => return Err(AppError::new(format!("Неизвестная система кодов «{s}»: DXMod понимает dik и vk."))),
        };
        let b = self.keymap_built(false)?;
        let known = b.map.possible.iter().any(|x| x.id == binding_id)
            || b.map.bindings.iter().any(|x| x.id == binding_id && x.reliability == KeyReliability::Possible);
        if !known {
            return Err(write::stale());
        }
        let mut s = store::load(&ctx.dxmod).map_err(|e| AppError::new(format!("Файл keymap.json не читается: {e}")))?;
        s.confirmed.insert(binding_id.to_string(), sys);
        store::save(&ctx.dxmod, &s).map_err(|e| AppError::new(format!("Не удалось сохранить keymap.json: {e}")))?;
        let b = self.keymap_built(true)?;
        let map = self.keymap_view(&b)?;
        self.events.emit(EV_KEYMAP, serde_json::to_value(&map).unwrap_or_default());
        Ok(map)
    }
}
