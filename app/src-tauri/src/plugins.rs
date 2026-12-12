//! Plugin list commands: `listPlugins`, `getPluginLimits`, `setPluginsEnabled`,
//! `movePlugins`, `setPluginLocked`. Writes go through the core writer (`plugins.txt`, `loadorder.txt`,
//! `lockedorder.txt`, refused while MO2 runs), after a throttled profile backup.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use doryx_core::pluginlists::{LockedEntry, LockedOrderFile, PluginsTxtLine};
use doryx_core::plugins::{MAX_FULL_PLUGINS, MAX_LIGHT_PLUGINS, PluginProblem as CoreProblem};
use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{PluginEntry, PluginList};

use crate::api::{PluginLimits, PluginProblem, PluginRow};
use crate::error::{AppError, AppResult};
use crate::state::{Core, Session, lock};

impl Core {
    /// `listPlugins`: plugins in load order.
    pub fn list_plugins(&self) -> AppResult<Vec<PluginRow>> {
        self.wait_ready();
        let guard = lock(&self.session);
        let Some(s) = guard.as_ref() else {
            return Ok(Vec::new());
        };
        let problems = problems_by_plugin(&s.plugins);
        Ok(s.plugins
            .plugins
            .iter()
            .map(|p| plugin_row(s, p, &problems))
            .collect())
    }

    /// `getPluginLimits`.
    pub fn get_plugin_limits(&self) -> AppResult<PluginLimits> {
        self.wait_ready();
        let guard = lock(&self.session);
        let (full, light) = guard
            .as_ref()
            .map(|s| (s.plugins.counts.active_full, s.plugins.counts.active_light))
            .unwrap_or((0, 0));
        Ok(PluginLimits {
            full,
            full_max: MAX_FULL_PLUGINS,
            light,
            light_max: MAX_LIGHT_PLUGINS,
        })
    }

    /// `setPluginsEnabled`: force-loaded primary plugins cannot be disabled.
    pub fn set_plugins_enabled(self: &Arc<Self>, names: &[String], enabled: bool) -> AppResult<()> {
        self.wait_ready();
        self.ensure_not_busy()?;
        let changed = self.with_session_mut(|s| {
            let Some(list) = with_plugins_active(&s.plugins, names, enabled) else {
                return Ok(false);
            };
            self.backup_profile(s, false, crate::backup::reason::PLUGIN_STATE);
            commit_plugins(s, list).map(|_| true)
        })?;
        self.sort_list_changed();
        if changed {
            self.plugin_archives_changed();
        }
        Ok(())
    }

    /// `movePlugins`: moves the plugins as one block before position `target_index` of
    /// the current list. Primary (force-loaded) and locked plugins do not move, and
    /// nothing can be placed above the primary block.
    pub fn move_plugins(self: &Arc<Self>, names: &[String], target_index: usize) -> AppResult<()> {
        self.wait_ready();
        self.ensure_not_busy()?;
        let wanted: HashSet<String> = names.iter().map(|n| fold_case(n).into_owned()).collect();
        let changed = self.with_session_mut(|s| {
            let current = &s.plugins.plugins;
            let movable = |p: &PluginEntry| {
                !p.force_loaded
                    && p.locked_index.is_none()
                    && wanted.contains(fold_case(&p.name).as_ref())
            };
            if !current.iter().any(movable) {
                return Ok(false);
            }
            let primary_block = current.iter().take_while(|p| p.force_loaded).count();
            let target = target_index.min(current.len());
            let insertion = current[..target]
                .iter()
                .filter(|p| !movable(p))
                .count()
                .max(primary_block);
            let (block, mut rest): (Vec<PluginEntry>, Vec<PluginEntry>) =
                current.iter().cloned().partition(|p| movable(p));
            let tail = rest.split_off(insertion.min(rest.len()));
            let mut ordered = rest;
            ordered.extend(block);
            ordered.extend(tail);
            if ordered.iter().zip(current).all(|(a, b)| a.name == b.name) {
                return Ok(false);
            }
            let mut list = s.plugins.clone();
            list.plugins = ordered;
            list.reapply_locks();
            self.backup_profile(s, false, crate::backup::reason::PLUGIN_ORDER);
            commit_plugins(s, list).map(|_| true)
        })?;
        self.sort_list_changed();
        if changed {
            self.plugin_archives_changed();
        }
        Ok(())
    }

    /// Active plugins or their order changed: the archives the game loads change with them, so
    /// «Данные» and «BSA/BA2» rebuild for the same conflict index (new generation).
    pub(crate) fn plugin_archives_changed(&self) {
        self.vdata_index_installed();
    }

    /// `setPluginLocked`: pins the plugins to their current load-order index in
    /// `lockedorder.txt` (MO2 format; like MO2 only enabled, not force-loaded plugins can be
    /// pinned) or removes the pins. The smart sort never moves a pinned plugin.
    pub fn set_plugin_locked(self: &Arc<Self>, names: &[String], locked: bool) -> AppResult<()> {
        self.wait_ready();
        self.ensure_not_busy()?;
        let wanted: HashSet<String> = names.iter().map(|n| fold_case(n).into_owned()).collect();
        if wanted.is_empty() {
            return Ok(());
        }
        let changed = self.with_session_mut(|s| {
            let mut list = s.plugins.clone();
            let before = list.locks.clone();
            if locked {
                let mut refused = 0usize;
                for p in &s.plugins.plugins {
                    if !wanted.contains(fold_case(&p.name).as_ref()) {
                        continue;
                    }
                    match p.load_order {
                        Some(index) if !p.force_loaded => {
                            match list.locks.iter_mut().find(|l| eq_fold(&l.name, &p.name)) {
                                Some(l) => l.index = index,
                                None => list.locks.push(LockedEntry {
                                    name: p.name.clone(),
                                    index,
                                }),
                            }
                        }
                        _ => refused += 1,
                    }
                }
                if refused > 0 && list.locks == before {
                    return Err(AppError::new(
                        "Закрепить можно только включённый плагин. Основные файлы игры и так \
                         всегда стоят на своих местах.",
                    ));
                }
            } else {
                list.locks
                    .retain(|l| !wanted.contains(fold_case(&l.name).as_ref()));
            }
            if list.locks == before {
                return Ok(false);
            }
            list.reapply_locks();
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile(s, false, crate::backup::reason::PLUGIN_LOCKS);
            commit_plugins(s, list)?;
            Ok(true)
        })?;
        if changed {
            self.events.mods_changed();
            self.sort_list_changed();
        }
        Ok(())
    }
}

/// `list` with the named plugins switched on or off (`setPluginsEnabled`, «Советы LOOT»):
/// force-loaded primaries never change; pins are re-applied. `None` when nothing changes.
pub(crate) fn with_plugins_active(list: &PluginList, names: &[String], enabled: bool) -> Option<PluginList> {
    let wanted: HashSet<String> = names.iter().map(|n| fold_case(n).into_owned()).collect();
    let mut list = list.clone();
    let mut changed = false;
    for p in &mut list.plugins {
        if !p.force_loaded && p.active != enabled && wanted.contains(fold_case(&p.name).as_ref()) {
            p.active = enabled;
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    list.reapply_locks();
    Some(list)
}

/// Writes the three plugin files for `list` and makes it the session's list; the
/// profile's in-memory copies of the files follow, so later rebuilds keep the order.
pub(crate) fn commit_plugins(s: &mut Session, list: PluginList) -> AppResult<()> {
    let unencodable = s.instance.write_plugin_list(&s.profile.name, &list)?;
    if !unencodable.is_empty() {
        eprintln!("plugins.txt: names not representable in the ANSI code page: {unencodable:?}");
    }
    s.profile.loadorder = Some(
        list.loadorder_names()
            .into_iter()
            .map(str::to_string)
            .collect(),
    );
    s.profile.plugins_txt = Some(
        list.plugins_txt_lines()
            .into_iter()
            .map(|(name, active)| PluginsTxtLine {
                name: name.to_string(),
                active,
            })
            .collect(),
    );
    s.profile.locked_order = Some(LockedOrderFile {
        entries: list.locks.clone(),
        invalid_lines: Vec::new(),
    });
    s.plugins = list;
    Ok(())
}

fn plugin_row(
    s: &Session,
    p: &PluginEntry,
    problems: &HashMap<String, Vec<PluginProblem>>,
) -> PluginRow {
    let (provider_mod_id, provider_mod_name) = match p.origin_name.as_str() {
        "Data" if p.origin == 0 => (None, None),
        name => (
            s.ids.get(name),
            Some(name.strip_suffix("_separator").unwrap_or(name).to_string()),
        ),
    };
    PluginRow {
        name: p.name.clone(),
        load_index: p.index.clone(),
        enabled: p.active,
        is_primary: p.primary,
        is_master: p.is_master,
        is_light: p.is_light,
        light_eligible: p.light_eligible == Some(true),
        provider_mod_id,
        provider_mod_name,
        masters: p.masters.clone(),
        locked: p.locked_index.is_some(),
        problems: problems
            .get(fold_case(&p.name).as_ref())
            .cloned()
            .unwrap_or_default(),
    }
}

/// Core problems translated to the contract and grouped by the plugin they concern.
fn problems_by_plugin(list: &PluginList) -> HashMap<String, Vec<PluginProblem>> {
    let mut out: HashMap<String, Vec<PluginProblem>> = HashMap::new();
    let mut add = |plugin: &str, kind, severity, text: String| {
        out.entry(fold_case(plugin).into_owned())
            .or_default()
            .push(PluginProblem {
                kind,
                severity,
                text,
            });
    };
    for problem in &list.problems {
        match problem {
            CoreProblem::MissingMaster { plugin, master } => add(
                plugin,
                "missingMaster",
                "error",
                format!("Нет мастера {master}"),
            ),
            CoreProblem::InactiveMaster { plugin, master } => add(
                plugin,
                "missingMaster",
                "error",
                format!("Мастер {master} отключён"),
            ),
            CoreProblem::MasterLoadsAfter { plugin, master } => add(
                plugin,
                "masterBelowDependent",
                "error",
                format!("Мастер {master} загружается ниже этого плагина"),
            ),
            CoreProblem::NonMasterBeforeMaster { master, non_master } => add(
                master,
                "nonMasterAboveMaster",
                "warning",
                format!(
                    "Стоит ниже обычного плагина {non_master}, но игра загрузит его раньше \
                     (мастера всегда идут первыми)"
                ),
            ),
            CoreProblem::LockNotHonored {
                plugin,
                locked_index,
                actual,
            } => add(
                plugin,
                "message",
                "warning",
                match actual {
                    Some(a) => format!("Закреплён на позиции {locked_index}, но стоит на {a}"),
                    None => format!("Закреплён на позиции {locked_index}, но отключён"),
                },
            ),
            CoreProblem::UnreadableHeader { plugin, error } => add(
                plugin,
                "message",
                "error",
                format!("Не удалось прочитать заголовок плагина: {error}"),
            ),
            CoreProblem::LightEligible { plugin } => add(
                plugin,
                "message",
                "info",
                "Можно пометить как ESL (лёгкий плагин)".into(),
            ),
            CoreProblem::TooManyFullPlugins { .. } | CoreProblem::TooManyLightPlugins { .. } => {}
        }
    }
    out
}
