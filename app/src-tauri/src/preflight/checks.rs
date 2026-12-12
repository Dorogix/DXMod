//! Quick checks: run on every `preflightReport`, from the session and a few small reads (MO2
//! process, Root state and plan, SKSE loader and runtime DLL, plugin list problems, plugins
//! checked in `plugins.txt` without a file anywhere, executables, game INIs, free disk space). The session lock is held only to copy what they
//! need.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use doryx_core::plugins::{MAX_FULL_PLUGINS, MAX_LIGHT_PLUGINS, PluginProblem};
use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{Executable as CoreExecutable, Instance, ModKind, PluginList};

use super::{Check, FixPlan, category, examples, ids, item, risk};
use crate::api::PreflightItem;
use crate::error::AppError;
use crate::launch::{
    binary_available, enabled_root_dirs, find_file_ci, primary_index, root_deployer,
};
use crate::recovery::{other_dxmod_owner, stale_deployers};
use crate::ru;
use crate::state::{Core, UserDirs, lock};

/// Full plugins above this count get a warning.
const FULL_WARN: usize = 240;
/// Free space below this on the game or saves drive is a warning.
pub const LOW_SPACE: u64 = 5 << 30;

/// What the quick checks need, copied from the session.
struct Quick {
    instance: Arc<Instance>,
    root_dirs: Vec<PathBuf>,
    plugins: PluginList,
    /// (name, enabled, folder) of the regular mods.
    mods: Vec<(String, bool, Option<PathBuf>)>,
    game_version: Option<String>,
    profile_dir: PathBuf,
    local_settings: bool,
    local_saves: bool,
    user_dirs: Option<UserDirs>,
    /// Plugins checked in `plugins.txt` (`*name`).
    active_listed: Vec<String>,
    /// Folders of the mods that are not in the virtual Data (disabled, backups).
    other_dirs: Vec<PathBuf>,
}

/// Plugins checked in `plugins.txt` of the session's profile.
pub(crate) fn active_listed(s: &crate::state::Session) -> Vec<String> {
    s.profile
        .plugins_txt
        .iter()
        .flatten()
        .filter(|l| l.active)
        .map(|l| l.name.clone())
        .collect()
}

/// Folders of the session's mods that are not in the virtual Data (disabled mods, backups).
pub(crate) fn other_dirs(s: &crate::state::Session) -> Vec<PathBuf> {
    s.profile
        .mods
        .iter()
        .filter(|m| !m.enabled || m.kind == ModKind::Backup)
        .filter_map(|m| m.path.clone())
        .collect()
}

/// Plugins checked in `plugins.txt` whose file is nowhere: not in the plugin list (the game's
/// Data, the enabled mods, Overwrite) and not in `other_dirs` either (a disabled mod keeps the
/// line of its plugin on purpose: enabled again, the plugin is back at its place). The game's
/// primary plugins are left to the game. In the order of the file, each once.
pub(crate) fn active_without_file(
    list: &PluginList,
    active: &[String],
    primary: &[String],
    other_dirs: &[PathBuf],
) -> Vec<String> {
    use std::collections::HashSet;
    let present: HashSet<String> = list
        .plugins
        .iter()
        .map(|p| fold_case(&p.name).into_owned())
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for n in active {
        let f = fold_case(n).into_owned();
        if !present.contains(&f) && !primary.iter().any(|p| eq_fold(p, n)) && seen.insert(f) {
            out.push(n.clone());
        }
    }
    if out.is_empty() || other_dirs.is_empty() {
        return out;
    }
    // One listing per folder, only when something is missing.
    let elsewhere: HashSet<String> = other_dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| fold_case(&e.file_name().to_string_lossy()).into_owned())
        .filter(|n| seen.contains(n))
        .collect();
    out.retain(|n| !elsewhere.contains(fold_case(n).as_ref()));
    out
}

impl Core {
    /// The quick checks (`None` without an open instance).
    pub(crate) fn quick_checks(self: &Arc<Self>) -> Option<Vec<Check>> {
        let busy = self.events.game().is_busy();
        let q = {
            let guard = lock(&self.session);
            let s = guard.as_ref()?;
            self.quick_of(s)
        };
        Some(self.run_quick(q, busy))
    }

    /// The quick checks on another session than the active one («Примерочная»: the try-on
    /// session built in memory, never installed). The environment checks (MO2, Root) are the
    /// same for every session of the instance.
    pub(crate) fn quick_checks_for(self: &Arc<Self>, s: &crate::state::Session) -> Vec<Check> {
        let busy = self.events.game().is_busy();
        self.run_quick(self.quick_of(s), busy)
    }

    fn quick_of(&self, s: &crate::state::Session) -> Quick {
        Quick {
            instance: s.instance.clone(),
            root_dirs: enabled_root_dirs(s),
            plugins: s.plugins.clone(),
            mods: s
                .profile
                .mods
                .iter()
                .filter(|m| m.kind == ModKind::Regular)
                .map(|m| (m.name.clone(), m.enabled, m.path.clone()))
                .collect(),
            game_version: s.game_version.clone(),
            profile_dir: s.profile.dir.clone(),
            local_settings: s.profile.settings.local_settings == Some(true),
            local_saves: s.profile.settings.local_saves == Some(true),
            user_dirs: s.user_dirs(self.user_dirs.as_ref()).ok(),
            active_listed: active_listed(s),
            other_dirs: other_dirs(s),
        }
    }

    fn run_quick(self: &Arc<Self>, q: Quick, busy: bool) -> Vec<Check> {
        let mut out = Vec::new();
        let inst = &q.instance;
        if let Ok(Some(pid)) = inst.mo2_process() {
            out.push(
                Check::new(
                    ids::MO2_RUNNING,
                    category::ENVIRONMENT,
                    "error",
                    "Mod Organizer 2 запущен",
                    format!(
                        "MO2 работает с этой сборкой (процесс {pid}). Пока он открыт, DXMod не \
                         сохраняет изменения и не запускает игру. Закройте MO2."
                    ),
                )
                .sticky(),
            );
        }
        if let Some(build) = doryx_vfs::mo2_root_build(&inst.dir, &inst.game.path) {
            out.push(
                Check::new(
                    ids::MO2_ROOT_BUILD,
                    category::ENVIRONMENT,
                    "error",
                    "Активна сборка Root Builder в MO2",
                    format!(
                        "MO2 развернул файлы Root и не убрал их ({}). Откройте MO2 и выполните \
                         Root Builder → Clear, иначе файлы игры перемешаются.",
                        build.display()
                    ),
                )
                .sticky(),
            );
        }
        if !busy {
            let stale = stale_deployers(&self.paths.data_dir, inst);
            if let Some(pid) = stale.iter().find_map(other_dxmod_owner) {
                out.push(
                    Check::new(
                        ids::ROOT_IN_USE,
                        category::ENVIRONMENT,
                        "error",
                        "Сборка занята другой копией DXMod",
                        format!(
                            "Другая копия DXMod (процесс {pid}) развернула файлы Root в папке игры \
                             и ещё работает. Дождитесь завершения её игры или закройте её."
                        ),
                    )
                    .sticky(),
                );
            } else if let Some(d) = stale.first() {
                out.push(
                    Check::new(
                        ids::ROOT_STALE,
                        category::ENVIRONMENT,
                        "warning",
                        "Не убрано прошлое развёртывание Root",
                        format!(
                            "Файлы Root от прошлого запуска DXMod остались в папке игры (например, \
                             после вылета). Их нужно убрать и вернуть оригиналы ({}).",
                            d.state_path().display()
                        ),
                    )
                    .sticky()
                    .fix(
                        "Исправить",
                        risk::CHANGES_FILES,
                        FixPlan::RootRecover,
                    ),
                );
            } else if let Some(plan) = root_plan_check(inst, &q.root_dirs) {
                out.push(plan);
            }
        }
        let exes: Vec<&CoreExecutable> = inst.executables.iter().filter(|e| !e.hide).collect();
        let primary = primary_index(&exes).map(|i| exes[i]);
        skse_checks(&q, primary, &mut out);
        plugin_checks(&q, &mut out);
        missing_file_checks(&q, &mut out);
        exe_checks(&q, &exes, primary, &mut out);
        ini_checks(&q, &mut out);
        disk_checks(&q, &mut out);
        out
    }
}

/// What the launch will do to the game folder: Root files linked in and game files
/// replaced (backed up and put back after the game exits). Computed without writing.
fn root_plan_check(inst: &Instance, root_dirs: &[PathBuf]) -> Option<Check> {
    let deployer = root_deployer(inst, root_dirs.to_vec());
    if deployer.config().mod_roots.is_empty() && !deployer.config().overwrite_root.is_dir() {
        return None; // the launch skips Root entirely
    }
    let plan = match deployer.plan() {
        Ok(p) => p,
        Err(e) => {
            return Some(Check::new(
                ids::ROOT_PLAN,
                category::ENVIRONMENT,
                "error",
                "Root: развёртывание невозможно",
                AppError::from(e).0,
            ));
        }
    };
    if plan.files.is_empty() {
        return None;
    }
    let (links, replaced) = (plan.files.len(), plan.replaces.len());
    let mut detail = format!(
        "Папка игры: {}. После выхода из игры ссылки убираются.",
        inst.game.path.display()
    );
    let mut items: Vec<PreflightItem> = Vec::new();
    if replaced > 0 {
        let names: Vec<String> = plan
            .replaces
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        detail.push_str(&format!(
            " Заменяются: {}. Оригиналы на время игры переносятся в {}.",
            examples(&names, ", "),
            deployer.backup_dir().display()
        ));
        items = names
            .iter()
            .map(|n| item(n.clone(), None, Some(&inst.game.path.join(n)), None))
            .collect();
    }
    Some(
        Check::new(
            ids::ROOT_PLAN,
            category::ENVIRONMENT,
            if replaced > 0 { "warning" } else { "info" },
            root_plan_title(links, replaced),
            detail,
        )
        .items(items),
    )
}

/// «Root: будет создано N ссылок в папке игры, заменено M файлов игры (будут возвращены
/// после выхода)», with the Russian forms agreeing with N and M.
pub fn root_plan_title(links: usize, replaced: usize) -> String {
    let created = format!(
        "{} {}",
        ru::plural(links, ["будет создана", "будут созданы", "будет создано"]),
        ru::count(links, ["ссылка", "ссылки", "ссылок"])
    );
    let games = if replaced == 0 {
        "файлы игры не заменяются".to_string()
    } else {
        format!(
            "{} {} игры ({} после выхода)",
            ru::plural(replaced, ["заменён", "заменены", "заменено"]),
            ru::count(replaced, ["файл", "файла", "файлов"]),
            ru::plural(
                replaced,
                ["будет возвращён", "будут возвращены", "будут возвращены"]
            )
        )
    };
    format!("Root: {created} в папке игры, {games}")
}

/// `skse64_<a>_<b>_<c>.dll` for a game version `a.b.c.d`.
pub fn skse_dll_for(version: &str) -> Option<String> {
    let parts: Vec<&str> = version.split('.').collect();
    (parts.len() >= 3).then(|| format!("skse64_{}_{}_{}.dll", parts[0], parts[1], parts[2]))
}

/// SKSE runtime DLLs (`skse64_1_6_1170.dll`) in a folder.
pub(crate) fn skse_dlls(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let l = name.to_ascii_lowercase();
            let digits = l.strip_prefix("skse64_")?.strip_suffix(".dll")?;
            digits
                .split('_')
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                .then_some(name)
        })
        .collect()
}

fn skse_checks(q: &Quick, primary: Option<&CoreExecutable>, out: &mut Vec<Check>) {
    let game = &q.instance.game.path;
    let mut dirs: Vec<PathBuf> = vec![game.clone()];
    dirs.extend(q.root_dirs.iter().cloned());
    dirs.push(q.instance.paths.overwrite.join("Root"));
    let loader = dirs.iter().any(|d| d.join("skse64_loader.exe").is_file());
    let uses_skse = primary.is_some_and(|e| {
        e.binary.file_name().is_some_and(|f| {
            f.to_string_lossy()
                .eq_ignore_ascii_case("skse64_loader.exe")
        })
    });
    if !loader {
        if uses_skse {
            out.push(Check::new(
                ids::SKSE_MISSING,
                category::GAME,
                "error",
                "Не найден SKSE",
                "Основная программа запускает skse64_loader.exe, но его нет ни в папке игры, ни в \
                 папках Root включённых модов. Установите SKSE64 (стартовый пакет).",
            ));
        }
        return;
    }
    let Some(version) = q.game_version.as_deref() else {
        return;
    };
    let Some(wanted) = skse_dll_for(version) else {
        return;
    };
    let found: Vec<String> = dirs.iter().flat_map(|d| skse_dlls(d)).collect();
    if !found.iter().any(|f| f.eq_ignore_ascii_case(&wanted)) {
        let have = if found.is_empty() {
            "его файла нет ни для одной версии игры".to_string()
        } else {
            format!("есть только SKSE для другой версии ({})", found.join(", "))
        };
        out.push(
            Check::new(
                ids::SKSE_VERSION,
                category::GAME,
                "error",
                "SKSE не подходит к версии игры",
                format!(
                    "Вашей Skyrim {version} нужен SKSE, сделанный под эту версию ({wanted}), а \
                     {have}. Без него моды SKSE работать не будут. Установите SKSE для своей \
                     версии игры."
                ),
            )
            .items(
                found
                    .iter()
                    .map(|f| {
                        item(
                            f.clone(),
                            None,
                            None,
                            Some(format!("SKSE для другой версии игры, нужен {wanted}")),
                        )
                    })
                    .collect(),
            ),
        );
    }
}

/// The provider of a plugin for items: `None` for the game's Data.
fn provider(list: &PluginList, plugin: &str) -> Option<String> {
    list.find(plugin)
        .map(|p| p.origin_name.clone())
        .filter(|o| o != "Data")
}

/// A disabled mod that has `master` at its root.
fn disabled_mod_with(q: &Quick, master: &str) -> Option<String> {
    q.mods
        .iter()
        .rev()
        .filter(|(_, enabled, _)| !enabled)
        .find(|(_, _, p)| {
            p.as_ref()
                .is_some_and(|p| find_file_ci(p, master).is_some())
        })
        .map(|(n, _, _)| n.clone())
}

fn push_unique(v: &mut Vec<String>, s: &str) {
    if !v.iter().any(|x| eq_fold(x, s)) {
        v.push(s.to_string());
    }
}

/// «Включены плагины без файла»: checked lines left behind by a mod folder deleted by hand (the
/// mod's line drops at load, its plugin's lines stay). Fix: the lines out of `plugins.txt` and
/// `loadorder.txt` (with a profile backup).
fn missing_file_checks(q: &Quick, out: &mut Vec<Check>) {
    let names = active_without_file(
        &q.plugins,
        &q.active_listed,
        &q.instance.game.primary_plugins,
        &q.other_dirs,
    );
    if names.is_empty() {
        return;
    }
    out.push(
        Check::new(
            ids::PLUGINS_WITHOUT_FILE,
            category::PLUGINS,
            "warning",
            format!("Включены плагины без файла: {}", names.len()),
            format!(
                "В plugins.txt отмечены плагины, файлов которых нет ни в одном моде, ни в Data, ни \
                 в Overwrite (например, папку мода удалили вручную): {}. Игра их пропустит, но \
                 строки остаются в списках. «Убрать из списка» удалит их из plugins.txt и \
                 loadorder.txt (с резервной копией профиля); файлы и моды не трогаются.",
                examples(&names, ", ")
            ),
        )
        .items(
            names
                .iter()
                .map(|n| {
                    item(
                        n.clone(),
                        None,
                        None,
                        Some("файла нет ни в одном моде, ни в Data, ни в Overwrite".into()),
                    )
                })
                .collect(),
        )
        .fix(
            "Убрать из списка",
            risk::SAFE,
            FixPlan::DropPluginLines(names),
        ),
    );
}

fn plugin_checks(q: &Quick, out: &mut Vec<Check>) {
    let list = &q.plugins;
    let mut missing_items = Vec::new();
    let mut missing_text = Vec::new();
    let mut activate: Vec<String> = Vec::new();
    let mut deactivate: Vec<String> = Vec::new();
    let mut enable_mods: Vec<String> = Vec::new();
    let mut order = Vec::new();
    let mut order_items = Vec::new();
    let mut non_master = Vec::new();
    let mut unreadable = Vec::new();
    let mut locks = Vec::new();
    for p in &list.problems {
        match p {
            PluginProblem::MissingMaster { plugin, master } => {
                missing_text.push(format!("{plugin} → нет {master}"));
                let note = match disabled_mod_with(q, master) {
                    Some(m) => {
                        push_unique(&mut enable_mods, &m);
                        push_unique(&mut activate, master);
                        format!("нужен {master}: он есть в выключенном моде «{m}»")
                    }
                    None => {
                        push_unique(&mut deactivate, plugin);
                        format!("нужен {master}, его нет в сборке")
                    }
                };
                missing_items.push(item(
                    plugin.clone(),
                    provider(list, plugin).as_deref(),
                    None,
                    Some(note),
                ));
            }
            PluginProblem::InactiveMaster { plugin, master } => {
                missing_text.push(format!("{plugin} → отключён {master}"));
                push_unique(&mut activate, master);
                missing_items.push(item(
                    plugin.clone(),
                    provider(list, plugin).as_deref(),
                    None,
                    Some(format!(
                        "нужен {master}: он есть, но отключён в списке плагинов"
                    )),
                ));
            }
            PluginProblem::MasterLoadsAfter { plugin, master } => {
                order.push(format!("{master} ниже {plugin}"));
                order_items.push(item(
                    master.clone(),
                    provider(list, master).as_deref(),
                    None,
                    Some(format!("загружается после зависимого {plugin}")),
                ));
            }
            PluginProblem::NonMasterBeforeMaster { master, .. } => non_master.push(master.clone()),
            PluginProblem::UnreadableHeader { plugin, error } => {
                unreadable.push((plugin.clone(), error.clone()))
            }
            PluginProblem::LockNotHonored { plugin, .. } => locks.push(plugin.clone()),
            _ => {}
        }
    }
    if !missing_items.is_empty() {
        let label = if deactivate.is_empty() && !enable_mods.is_empty() {
            "Включить мод с мастером"
        } else if activate.is_empty() && enable_mods.is_empty() {
            "Отключить плагин"
        } else if deactivate.is_empty() && enable_mods.is_empty() {
            "Включить мастер"
        } else {
            "Исправить"
        };
        let mut what = Vec::new();
        if !enable_mods.is_empty() {
            what.push(format!(
                "включит моды с мастерами ({})",
                examples(&enable_mods, ", ")
            ));
        }
        if !activate.is_empty() {
            what.push(format!("отметит мастера ({})", examples(&activate, ", ")));
        }
        if !deactivate.is_empty() {
            what.push(format!(
                "отключит плагины, чьих мастеров нет в сборке ({})",
                examples(&deactivate, ", ")
            ));
        }
        out.push(
            Check::new(
                ids::MISSING_MASTERS,
                category::PLUGINS,
                "error",
                "Не хватает мастер-файлов",
                format!(
                    "{} включённых плагинов ссылаются на отсутствующие или отключённые мастера; \
                     игра вылетит при загрузке. {}. Исправление {} (с резервной копией профиля).",
                    missing_items.len(),
                    examples(&missing_text, "; "),
                    what.join(", ")
                ),
            )
            .items(missing_items)
            .fix(
                label,
                risk::SAFE,
                FixPlan::Plugins {
                    enable_mods,
                    activate,
                    deactivate,
                },
            ),
        );
    }
    if !order.is_empty() {
        out.push(
            Check::new(
                ids::MASTER_ORDER,
                category::PLUGINS,
                "error",
                "Мастер загружается после зависимого плагина",
                format!(
                    "{} случаев: игра не найдёт записи мастера. {}. Поставьте мастер выше \
                     (умная сортировка сделает это сама).",
                    order.len(),
                    examples(&order, "; ")
                ),
            )
            .items(order_items),
        );
    }
    if !non_master.is_empty() {
        out.push(
            Check::new(
                ids::NON_MASTER_ORDER,
                category::PLUGINS,
                "info",
                "Мастера стоят ниже обычных плагинов",
                format!(
                    "Игра всё равно загрузит их раньше, поэтому реальный порядок отличается от \
                     списка ({}). {}",
                    crate::ru::count(non_master.len(), ["плагин", "плагина", "плагинов"]),
                    examples(&non_master, "; ")
                ),
            )
            .items(
                non_master
                    .iter()
                    .map(|p| item(p.clone(), provider(list, p).as_deref(), None, None))
                    .collect(),
            ),
        );
    }
    if !unreadable.is_empty() {
        let names: Vec<String> = unreadable.iter().map(|(p, _)| p.clone()).collect();
        out.push(
            Check::new(
                ids::UNREADABLE,
                category::PLUGINS,
                "warning",
                "Повреждённые плагины",
                format!(
                    "Не удалось прочитать заголовок {}. {}",
                    crate::ru::count(unreadable.len(), ["плагина", "плагинов", "плагинов"]),
                    examples(&names, "; ")
                ),
            )
            .items(
                unreadable
                    .iter()
                    .map(|(p, e)| {
                        let path = list.find(p).map(|x| x.path.clone());
                        item(
                            p.clone(),
                            provider(list, p).as_deref(),
                            path.as_deref(),
                            Some(e.clone()),
                        )
                    })
                    .collect(),
            ),
        );
    }
    if !locks.is_empty() {
        out.push(
            Check::new(
                ids::LOCKS,
                category::PLUGINS,
                "info",
                "Закреплённые плагины не на своих местах",
                format!(
                    "{} из lockedorder.txt. {}",
                    crate::ru::count(locks.len(), ["плагин", "плагина", "плагинов"]),
                    examples(&locks, "; ")
                ),
            )
            .items(
                locks
                    .iter()
                    .map(|p| item(p.clone(), provider(list, p).as_deref(), None, None))
                    .collect(),
            ),
        );
    }
    let c = &list.counts;
    if c.active_full > MAX_FULL_PLUGINS {
        out.push(Check::new(
            ids::FULL_LIMIT,
            category::PLUGINS,
            "error",
            format!(
                "Превышен лимит полных плагинов: {} из {MAX_FULL_PLUGINS}",
                c.active_full
            ),
            format!(
                "Включено {} полных плагинов при лимите {MAX_FULL_PLUGINS}: лишние игра не \
                 загрузит. Отключите лишние или пометьте подходящие как ESL.",
                c.active_full
            ),
        ));
    } else if c.active_full > FULL_WARN {
        let left = MAX_FULL_PLUGINS - c.active_full;
        out.push(Check::new(
            ids::FULL_LIMIT,
            category::PLUGINS,
            "warning",
            format!(
                "Почти исчерпан лимит полных плагинов: {} из {MAX_FULL_PLUGINS}",
                c.active_full
            ),
            format!(
                "Включено {} полных плагинов из {MAX_FULL_PLUGINS}, {} {}. Новые плагины ставьте \
                 с флагом ESL (лёгких сейчас {} из {MAX_LIGHT_PLUGINS}).",
                c.active_full,
                ru::plural(left, ["свободен", "свободно", "свободно"]),
                ru::count(left, ["слот", "слота", "слотов"]),
                c.active_light
            ),
        ));
    }
    if c.active_light > MAX_LIGHT_PLUGINS {
        out.push(Check::new(
            ids::LIGHT_LIMIT,
            category::PLUGINS,
            "error",
            format!(
                "Превышен лимит лёгких плагинов: {} из {MAX_LIGHT_PLUGINS}",
                c.active_light
            ),
            format!(
                "Включено {} лёгких плагинов при лимите {MAX_LIGHT_PLUGINS}.",
                c.active_light
            ),
        ));
    }
}

fn exe_checks(
    q: &Quick,
    exes: &[&CoreExecutable],
    primary: Option<&CoreExecutable>,
    out: &mut Vec<Check>,
) {
    let inst = &q.instance;
    if let Some(p) = primary
        && !binary_available(p, inst, &q.root_dirs)
    {
        out.push(
            Check::new(
                ids::EXE_PRIMARY_MISSING,
                category::ENVIRONMENT,
                "error",
                "Не найдена программа запуска игры",
                format!(
                    "«{}» указывает на {}, но такого файла нет (и его не даёт ни одна папка Root).",
                    p.title,
                    p.binary.display()
                ),
            )
            .items(vec![item(p.title.clone(), None, Some(&p.binary), None)]),
        );
    }
    let missing: Vec<&CoreExecutable> = exes
        .iter()
        .filter(|e| primary.is_none_or(|p| !std::ptr::eq(**e, p)))
        .filter(|e| !binary_available(e, inst, &q.root_dirs))
        .copied()
        .collect();
    if !missing.is_empty() {
        let titles: Vec<String> = missing.iter().map(|e| e.title.clone()).collect();
        out.push(
            Check::new(
                ids::EXE_TOOLS_MISSING,
                category::ENVIRONMENT,
                "info",
                "Некоторые инструменты не найдены",
                format!(
                    "{} программ из списка MO2 указывают на несуществующие файлы: {}",
                    missing.len(),
                    titles.join(", ")
                ),
            )
            .items(
                missing
                    .iter()
                    .map(|e| {
                        item(
                            e.title.clone(),
                            None,
                            None,
                            Some(format!("нет файла {}", e.binary.display())),
                        )
                    })
                    .collect(),
            ),
        );
    }
}

/// `[section] key` values of an INI, in file order (case-insensitive names, values trimmed,
/// without an inline comment; the shared INI model).
pub(crate) fn ini_values(data: &[u8], section: &str, key: &str) -> Vec<String> {
    doryx_insight::ini::IniDoc::parse(data).values(section, key)
}

/// The game INIs of the profile (local settings) or My Games, in the order the game reads
/// them.
fn game_inis(q: &Quick) -> Vec<PathBuf> {
    let dir = if q.local_settings {
        Some(q.profile_dir.clone())
    } else {
        q.user_dirs.as_ref().map(|u| u.my_games.clone())
    };
    let Some(dir) = dir else {
        return Vec::new();
    };
    ["Skyrim.ini", "SkyrimCustom.ini"]
        .iter()
        .filter_map(|n| find_file_ci(&dir, n))
        .collect()
}

/// `[Archive] bInvalidateOlderFiles=1` together with an empty `sResourceDataDirsFinal=`: the
/// Skyrim LE archive-invalidation tweak; in SE loose files already win over BSAs, and the
/// empty value removes the game's default (`STRINGS\`).
fn ini_checks(q: &Quick, out: &mut Vec<Check>) {
    let mut invalidate: Option<(PathBuf, String)> = None;
    let mut dirs_final: Option<(PathBuf, String)> = None;
    for p in game_inis(q) {
        let Ok(data) = std::fs::read(&p) else {
            continue;
        };
        if let Some(v) = ini_values(&data, "Archive", "bInvalidateOlderFiles").pop() {
            invalidate = Some((p.clone(), v));
        }
        if let Some(v) = ini_values(&data, "Archive", "sResourceDataDirsFinal").pop() {
            dirs_final = Some((p.clone(), v));
        }
    }
    let (Some((inv_file, inv)), Some((dirs_file, dirs))) = (invalidate, dirs_final) else {
        return;
    };
    if inv.trim() != "1" || !dirs.trim().is_empty() {
        return;
    }
    let mut files = vec![inv_file.clone()];
    if dirs_file != inv_file {
        files.push(dirs_file);
    }
    let items = files
        .iter()
        .map(|f| {
            item(
                f.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                None,
                Some(f),
                Some("[Archive] bInvalidateOlderFiles=1, sResourceDataDirsFinal=".into()),
            )
        })
        .collect();
    out.push(
        Check::new(
            ids::INI_ARCHIVE_INVALIDATION,
            category::INI,
            "warning",
            "Настройки «инвалидации архивов» из Skyrim LE",
            "В [Archive] стоят bInvalidateOlderFiles=1 и пустой sResourceDataDirsFinal=. Это \
             настройка для Skyrim LE: в Skyrim SE свободные файлы и так важнее BSA, а пустое \
             значение убирает то, что игра ставит по умолчанию (STRINGS\\). Исправление удалит \
             обе строки из INI профиля (с резервной копией).",
        )
        .items(items)
        .fix(
            "Исправить INI",
            risk::SAFE,
            FixPlan::IniRemoveKeys {
                files,
                section: "Archive".into(),
                keys: vec![
                    "bInvalidateOlderFiles".into(),
                    "sResourceDataDirsFinal".into(),
                ],
            },
        ),
    );
}

/// Free bytes on the volume of `path` (`None` when unknown).
#[cfg(windows)]
pub(crate) fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        probe = probe.parent()?.to_path_buf();
    }
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: NUL-terminated path; the out pointer is a valid u64, the others are null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub(crate) fn free_space(_path: &Path) -> Option<u64> {
    None
}

/// `D:` of a path (the volume root).
fn volume(path: &Path) -> String {
    path.components()
        .next()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `3,2 ГБ`.
pub(crate) fn gib(bytes: u64) -> String {
    format!("{:.1} ГБ", bytes as f64 / (1u64 << 30) as f64).replace('.', ",")
}

fn disk_checks(q: &Quick, out: &mut Vec<Check>) {
    let saves = if q.local_saves {
        Some(q.profile_dir.join("saves"))
    } else {
        q.user_dirs.as_ref().map(|u| u.my_games.join("Saves"))
    };
    let mut places: Vec<(&str, PathBuf)> = vec![("папка игры", q.instance.game.path.clone())];
    if let Some(s) = saves {
        places.push(("сохранения", s));
    }
    let mut items = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (what, p) in places {
        let vol = volume(&p);
        if seen.iter().any(|v| fold_case(v) == fold_case(&vol)) {
            continue;
        }
        seen.push(vol.clone());
        if let Some(free) = free_space(&p)
            && free < LOW_SPACE
        {
            items.push(item(
                format!("Диск {vol}"),
                None,
                Some(&p),
                Some(format!("{what}: свободно {}", gib(free))),
            ));
        }
    }
    if !items.is_empty() {
        out.push(
            Check::new(
                ids::DISK_SPACE,
                category::ENVIRONMENT,
                "warning",
                "Мало места на диске",
                format!(
                    "Свободно меньше {} на диске с игрой или сохранениями: игре нужно место для \
                     сохранений, кэша шейдеров и логов, иначе возможны вылеты и битые сохранения.",
                    gib(LOW_SPACE)
                ),
            )
            .items(items),
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn root_plan_titles() {
        assert_eq!(
            super::root_plan_title(5, 2),
            "Root: будет создано 5 ссылок в папке игры, заменены 2 файла игры (будут возвращены \
             после выхода)"
        );
        assert_eq!(
            super::root_plan_title(1, 1),
            "Root: будет создана 1 ссылка в папке игры, заменён 1 файл игры (будет возвращён \
             после выхода)"
        );
        assert_eq!(
            super::root_plan_title(22, 0),
            "Root: будут созданы 22 ссылки в папке игры, файлы игры не заменяются"
        );
    }

    #[test]
    fn skse_dll_names() {
        assert_eq!(
            super::skse_dll_for("1.6.1170.0").as_deref(),
            Some("skse64_1_6_1170.dll")
        );
        assert_eq!(super::skse_dll_for("1"), None);
    }

    #[test]
    fn ini_values_by_section() {
        let ini = b"\xEF\xBB\xBF[General]\r\nsLanguage=RUSSIAN\r\n[Archive]\r\nbInvalidateOlderFiles = 1\r\nsResourceDataDirsFinal=\r\n[archive]\r\nBINVALIDATEOLDERFILES=0\r\n";
        assert_eq!(
            super::ini_values(ini, "Archive", "bInvalidateOlderFiles"),
            ["1", "0"]
        );
        assert_eq!(
            super::ini_values(ini, "archive", "sResourceDataDirsFinal"),
            [""]
        );
        assert!(super::ini_values(ini, "General", "x").is_empty());
        assert_eq!(super::gib(3 << 30), "3,0 ГБ");
    }
}
