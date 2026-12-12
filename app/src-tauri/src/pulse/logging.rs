//! «Журнал Papyrus»: is the log on, and who decides it (design §1.8 / §2.6).
//!
//! `getPapyrusLogging` computes the effective chain in reading order:
//! 1. the game INIs of the profile (`LocalSettings=true`, mapped into My Games by the VFS) or of
//!    My Games: `Skyrim.ini`, `SkyrimPrefs.ini`, `SkyrimCustom.ini`;
//! 2. the INI named after every active plugin (`<plugin>.ini`, the VFS winner of that file, in
//!    load order) — read after `Skyrim.ini`, so `LegacyoftheDragonborn.ini` with
//!    `bEnableLogging=1` is what writes the owner's log;
//! 3. Papyrus Tweaks NG (`SKSE\Plugins\PapyrusTweaks.ini`): `bEnableDebugInformation` overrides
//!    `bLoadDebugInformation` (line numbers in stacks), and `iStackDumpTimeoutMS` says how long
//!    Papyrus is overloaded before it dumps stacks.
//!
//! The last link with a key wins. `setPapyrusLogging` runs only on the owner's click and refuses
//! while the game, MO2, a launch or a restore runs. It changes only the keys asked for (never
//! `bEnableProfiling` or debug info), keeps the file's encoding, line ends and comments, writes
//! atomically (temp + flush + write-through rename) and reads the file back:
//! - when a profile or My Games INI decides: `SkyrimCustom.ini` of the profile (a «Машина
//!   времени» event with a snapshot, after a profile backup) or of My Games (a copy in
//!   `<instance>\dxmod\backups\ini\<time>\` first, and a timeline note);
//! - when a plugin INI decides: the mod «DXMod — настройки Papyrus» at the top of the priority
//!   with a copy of that INI where only those keys change (the mod's own file is never edited);
//!   a modlist change, so a timeline event; undo = disable that mod.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ModKind, OriginKind};

use crate::api::{
    PapyrusLogging, PapyrusLoggingAction, PapyrusLoggingKind, PapyrusLoggingLink,
    PapyrusLoggingPlan, PapyrusLoggingWant, TimelineEventKind,
};
use crate::error::{AppError, AppResult};
use crate::launch::find_file_ci;
use crate::state::Core;

/// The override mod's folder name.
pub const OVERRIDE_MOD: &str = "DXMod — настройки Papyrus";
pub const KEY_LOGGING: &str = "bEnableLogging";
pub const KEY_TRACE: &str = "bEnableTrace";
const KEY_DEBUG: &str = "bLoadDebugInformation";
const PT_DEBUG: &str = "bEnableDebugInformation";
const PT_TIMEOUT: &str = "iStackDumpTimeoutMS";
const PT_INI: &str = r"SKSE\Plugins\PapyrusTweaks.ini";
const PT_DLL: &str = r"SKSE\Plugins\PapyrusTweaks.dll";
const GAME_INIS: [&str; 3] = ["Skyrim.ini", "SkyrimPrefs.ini", "SkyrimCustom.ini"];

/// Where a file of the chain comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// The profile or My Games.
    Game,
    /// The game's Data folder.
    Data,
    Mod(String),
    Overwrite,
}

/// One file of the chain.
#[derive(Debug, Clone)]
pub(crate) struct Link {
    pub file: PathBuf,
    pub kind: PapyrusLoggingKind,
    pub source: Source,
    /// `[Papyrus]` keys (Papyrus Tweaks: its relevant keys), as written, last one wins.
    pub values: BTreeMap<String, String>,
}

impl Link {
    fn get(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    fn name(&self) -> String {
        self.file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn r#mod(&self) -> Option<String> {
        match &self.source {
            Source::Mod(m) => Some(m.clone()),
            Source::Overwrite => Some("Overwrite".into()),
            _ => None,
        }
    }

    /// Russian: who this file is.
    /// Russian: «Файл X.ini мода «M»» (the subject of a sentence).
    fn whose(&self) -> String {
        let name = self.name();
        match &self.source {
            Source::Mod(m) => format!("Файл {name} мода «{m}»"),
            Source::Overwrite => format!("Файл {name} из папки overwrite"),
            Source::Data => format!("Файл игры {name}"),
            Source::Game => format!("Файл {name}"),
        }
    }

    fn who(&self) -> String {
        let name = self.name();
        match (&self.kind, &self.source) {
            (PapyrusLoggingKind::Profile, _) => format!("{name} профиля"),
            (PapyrusLoggingKind::MyGames, _) => format!("{name} в «Документы\\My Games»"),
            (PapyrusLoggingKind::PapyrusTweaks, _) => "Papyrus Tweaks NG (PapyrusTweaks.ini)".into(),
            (_, Source::Mod(m)) => format!("мод «{m}» ({name})"),
            (_, Source::Overwrite) => format!("папка overwrite ({name})"),
            (_, _) => format!("файл игры {name} (папка Data)"),
        }
    }
}

/// The chain and what it needs to be changed.
#[derive(Debug, Clone)]
pub(crate) struct Chain {
    pub links: Vec<Link>,
    /// The folder of the game INIs (profile with LocalSettings, else My Games).
    pub ini_dir: PathBuf,
    pub local_settings: bool,
    pub log_dir: Option<PathBuf>,
    pub mods_dir: PathBuf,
    /// Any game INI exists (else the game's defaults apply).
    pub any_ini: bool,
}

/// Whether `p` lies in a OneDrive folder (`%OneDrive%`, `%OneDriveConsumer%`,
/// `%OneDriveCommercial%`, or a path component named `OneDrive…`).
pub(crate) fn under_onedrive(p: &Path) -> bool {
    let lower = |x: &Path| x.to_string_lossy().to_lowercase();
    let path = lower(p);
    let by_env = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .filter(|r| !r.as_os_str().is_empty())
        .any(|r| {
            let r = lower(&r);
            path.starts_with(r.trim_end_matches('\\'))
        });
    by_env
        || p.components().any(|c| {
            c.as_os_str()
                .to_string_lossy()
                .to_lowercase()
                .starts_with("onedrive")
        })
}

/// A value as a bool (`1`, `true`; `0`, `false`; other numbers ≠ 0).
pub(crate) fn ini_bool(v: &str) -> Option<bool> {
    let t = v.trim().trim_matches('"');
    if t.eq_ignore_ascii_case("true") {
        return Some(true);
    }
    if t.eq_ignore_ascii_case("false") {
        return Some(false);
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    digits.parse::<i64>().ok().map(|n| n != 0)
}

impl Chain {
    /// The link (index) that decides `key` (Papyrus Tweaks excluded) and its value.
    pub fn decider(&self, key: &str) -> Option<(usize, bool)> {
        self.links
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, l)| l.kind != PapyrusLoggingKind::PapyrusTweaks)
            .find_map(|(i, l)| l.get(key).and_then(ini_bool).map(|b| (i, b)))
    }

    /// The effective value: the decider's, else the game's default (off) when any INI is read.
    pub fn effective(&self, key: &str) -> Option<bool> {
        match self.decider(key) {
            Some((_, b)) => Some(b),
            None if self.any_ini || !self.links.is_empty() => Some(false),
            None => None,
        }
    }

    fn pt(&self) -> Option<&Link> {
        self.links
            .iter()
            .find(|l| l.kind == PapyrusLoggingKind::PapyrusTweaks)
    }

    /// Papyrus Tweaks' overload time before a dump (ms), when it is installed.
    pub fn dump_timeout_ms(&self) -> Option<u32> {
        let v = self.pt()?.get(PT_TIMEOUT)?;
        v.trim().parse::<i64>().ok().filter(|n| *n > 0).map(|n| n as u32)
    }

    /// Debug info: Papyrus Tweaks' `bEnableDebugInformation` overrides `bLoadDebugInformation`.
    pub fn debug_info(&self) -> Option<bool> {
        if let Some(b) = self.pt().and_then(|l| l.get(PT_DEBUG)).and_then(ini_bool) {
            return Some(b);
        }
        self.effective(KEY_DEBUG)
    }

    pub fn to_api(&self) -> PapyrusLogging {
        let logging = self.effective(KEY_LOGGING);
        let decider = self.decider(KEY_LOGGING).map(|(i, _)| &self.links[i]);
        let decided_by = match (decider, logging) {
            (Some(l), _) => Some(l.who()),
            (None, Some(_)) => Some("по умолчанию игры (ключа bEnableLogging нет ни в одном INI)".into()),
            (None, None) => None,
        };
        let mut note = match (logging, decider) {
            (Some(true), Some(l)) if l.kind == PapyrusLoggingKind::PluginIni => match &l.source {
                Source::Mod(m) => format!(
                    "Журнал Papyrus включает мод «{m}» своим файлом {}. Настройка в Skyrim.ini \
                     профиля на него не влияет: этот файл читается позже.",
                    l.name()
                ),
                _ => format!(
                    "Журнал Papyrus включает {}. Настройка в Skyrim.ini профиля на него не \
                     влияет: этот файл читается позже.",
                    l.who()
                ),
            },
            (Some(true), Some(l)) => format!("Журнал Papyrus включён: {}.", l.who()),
            (Some(false), d) => {
                let mut t = "Журнал Papyrus выключен — «Пульс» видит только сейвы и журналы \
                             вылетов. Включить?"
                    .to_string();
                if let Some(l) = d.filter(|l| l.kind == PapyrusLoggingKind::PluginIni) {
                    t.push_str(&format!(" Выключает его {}.", l.who()));
                }
                t
            }
            _ => "Не удалось определить, включён ли журнал Papyrus: INI игры не найдены.".into(),
        };
        if let Some(pt) = self.pt()
            && pt.get(PT_DEBUG).and_then(ini_bool) == Some(true)
        {
            note.push_str(
                " Номера строк в стеках скриптов даёт Papyrus Tweaks NG (bEnableDebugInformation).",
            );
        }
        PapyrusLogging {
            logging,
            trace: self.effective(KEY_TRACE),
            debug_info: self.debug_info(),
            chain: self
                .links
                .iter()
                .map(|l| PapyrusLoggingLink {
                    file: l.file.display().to_string(),
                    kind: l.kind,
                    r#mod: l.r#mod(),
                    values: l.values.clone(),
                })
                .collect(),
            decided_by,
            log_dir: self.log_dir.as_ref().map(|p| p.display().to_string()),
            note,
        }
    }
}

/// Keys and values of one section (`None` = every section, keys before any header too), in
/// file order (the shared INI model; values without an inline comment).
pub(crate) fn section_values(data: &[u8], section: Option<&str>) -> Vec<(String, String)> {
    doryx_insight::ini::IniDoc::parse(data)
        .keys()
        .into_iter()
        .filter(|k| section.is_none_or(|s| k.section.as_deref().is_some_and(|x| eq_fold(x, s))))
        .map(|k| (k.key, k.value))
        .collect()
}

fn papyrus_map(data: &[u8]) -> BTreeMap<String, String> {
    let mut m: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in section_values(data, Some("Papyrus")) {
        m.retain(|old, _| !old.eq_ignore_ascii_case(&k));
        m.insert(k, v);
    }
    m
}

fn pt_map(data: &[u8]) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for (k, v) in section_values(data, None) {
        let keep = k.eq_ignore_ascii_case(PT_DEBUG)
            || k.eq_ignore_ascii_case(PT_TIMEOUT)
            || k.eq_ignore_ascii_case("bSummarizeStackDumps")
            || (k.starts_with("bDisable") && k.contains("Log"));
        if keep {
            m.retain(|old: &String, _| !old.eq_ignore_ascii_case(&k));
            m.insert(k, v);
        }
    }
    m
}

/// Sets `[section] key=value` for each pair through the shared INI model
/// (`doryx_insight::ini`): every line of the key in every block of that section gets the new
/// value (its spacing and inline comment kept); a missing key goes after the section's last
/// key; a missing section is appended. Encoding (BOM), line ends and every other byte stay as
/// they are (a file without a final newline keeps it that way). A file the model keeps
/// read-only (UTF-16, NUL bytes…) or a value it cannot write comes back unchanged — the caller
/// reads the file back and says so.
pub(crate) fn set_ini_keys(data: &[u8], section: &str, keys: &[(&str, &str)]) -> Vec<u8> {
    let edits: Vec<doryx_insight::ini::Edit> = keys
        .iter()
        .map(|(k, v)| doryx_insight::ini::Edit::Ensure {
            section: section.to_string(),
            key: (*k).to_string(),
            value: (*v).to_string(),
        })
        .collect();
    doryx_insight::ini::IniDoc::parse(data)
        .apply(&edits)
        .unwrap_or_else(|_| data.to_vec())
}

/// Inputs of the chain taken from the session.
struct ChainInput {
    ini_dir: PathBuf,
    local_settings: bool,
    my_games: Option<PathBuf>,
    mods_dir: PathBuf,
    data_dir: PathBuf,
    overwrite: PathBuf,
    /// Active plugins in load order.
    plugins: Vec<String>,
    index: Option<Arc<doryx_core::ConflictIndex>>,
    /// Enabled mods, ascending priority: (name, folder).
    mods: Vec<(String, PathBuf)>,
}

/// The VFS winner of a Data-relative file: (path, source).
fn winner(input: &ChainInput, rel: &str) -> Option<(PathBuf, Source)> {
    let locate = |dir: &Path| -> Option<PathBuf> {
        let mut cur = dir.to_path_buf();
        for part in rel.split('\\') {
            cur = find_file_ci(&cur, part).or_else(|| {
                let p = cur.join(part);
                p.exists().then_some(p)
            })?;
        }
        cur.is_file().then_some(cur)
    };
    if let Some(ix) = &input.index {
        let id = ix.winner(rel)?;
        let o = &ix.origins()[id as usize];
        let path = locate(&o.path)?;
        let source = match o.kind {
            OriginKind::GameData => Source::Data,
            OriginKind::Overwrite => Source::Overwrite,
            OriginKind::Mod => Source::Mod(o.name.clone()),
        };
        return Some((path, source));
    }
    // No conflict index yet: overwrite, then the mods from the highest priority, then Data.
    if let Some(p) = locate(&input.overwrite) {
        return Some((p, Source::Overwrite));
    }
    for (name, dir) in input.mods.iter().rev() {
        if let Some(p) = locate(dir) {
            return Some((p, Source::Mod(name.clone())));
        }
    }
    locate(&input.data_dir).map(|p| (p, Source::Data))
}

fn build_chain(input: &ChainInput) -> Chain {
    let mut links = Vec::new();
    let mut any_ini = false;
    let kind = if input.local_settings {
        PapyrusLoggingKind::Profile
    } else {
        PapyrusLoggingKind::MyGames
    };
    for name in GAME_INIS {
        if let Some(p) = find_file_ci(&input.ini_dir, name) {
            any_ini = true;
            let data = std::fs::read(&p).unwrap_or_default();
            links.push(Link {
                file: p,
                kind,
                source: Source::Game,
                values: papyrus_map(&data),
            });
        }
    }
    for plugin in &input.plugins {
        let Some(stem) = Path::new(plugin).file_stem() else { continue };
        let ini = format!("{}.ini", stem.to_string_lossy());
        if let Some((p, source)) = winner(input, &ini) {
            let data = std::fs::read(&p).unwrap_or_default();
            let values = papyrus_map(&data);
            if !values.is_empty() {
                links.push(Link {
                    file: p,
                    kind: PapyrusLoggingKind::PluginIni,
                    source,
                    values,
                });
            }
        }
    }
    if winner(input, PT_DLL).is_some()
        && let Some((p, source)) = winner(input, PT_INI)
    {
        let data = std::fs::read(&p).unwrap_or_default();
        links.push(Link {
            file: p,
            kind: PapyrusLoggingKind::PapyrusTweaks,
            source,
            values: pt_map(&data),
        });
    }
    Chain {
        links,
        ini_dir: input.ini_dir.clone(),
        local_settings: input.local_settings,
        log_dir: input.my_games.as_ref().map(|m| m.join("Logs").join("Script")),
        mods_dir: input.mods_dir.clone(),
        any_ini,
    }
}

/// Russian: what the change does, for titles («Журнал Papyrus включён»).
fn change_title(keys: &[(&str, bool)]) -> String {
    let word = |on: bool, m: bool| match (on, m) {
        (true, true) => "включён",
        (false, true) => "выключен",
        (true, false) => "включена",
        (false, false) => "выключена",
    };
    let log = keys.iter().find(|(k, _)| *k == KEY_LOGGING).map(|(_, v)| *v);
    let trace = keys.iter().find(|(k, _)| *k == KEY_TRACE).map(|(_, v)| *v);
    match (log, trace) {
        (Some(l), Some(t)) => format!(
            "Журнал Papyrus {}, трассировка {}",
            word(l, true),
            word(t, false)
        ),
        (Some(l), None) => format!("Журнал Papyrus {}", word(l, true)),
        (None, Some(t)) => format!("Трассировка Papyrus {}", word(t, false)),
        (None, None) => "Журнал Papyrus".into(),
    }
}

fn keys_text(keys: &[(&str, bool)]) -> String {
    keys.iter()
        .map(|(k, v)| format!("{k}={}", u8::from(*v)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a change needs (computed from the chain).
#[derive(Debug, Clone)]
pub(crate) struct Planned {
    pub plan: PapyrusLoggingPlan,
    pub keys: Vec<(&'static str, bool)>,
    /// The plugin INI link the override copies (override-mod).
    pub source: Option<Link>,
}

impl Core {
    /// The chain for the open session (waits up to 10 s for the conflict index; without it the
    /// mod folders are looked at directly).
    pub(crate) fn papyrus_chain(&self) -> AppResult<Chain> {
        let start = std::time::Instant::now();
        loop {
            let got = self.with_session(|s| {
                let fresh = s.index.is_some() && s.index_generation == s.generation;
                if !fresh && start.elapsed() < Duration::from_secs(10) {
                    return Ok(None);
                }
                let local_settings = s.profile.settings.local_settings == Some(true);
                let my_games = s.user_dirs(self.user_dirs.as_ref()).ok().map(|u| u.my_games);
                let ini_dir = if local_settings {
                    s.profile.dir.clone()
                } else {
                    my_games.clone().unwrap_or_else(|| s.profile.dir.clone())
                };
                Ok(Some(ChainInput {
                    ini_dir,
                    local_settings,
                    my_games,
                    mods_dir: s.instance.paths.mods.clone(),
                    data_dir: s.instance.game.data_dir.clone(),
                    overwrite: s.instance.paths.overwrite.clone(),
                    plugins: s
                        .plugins
                        .plugins
                        .iter()
                        .filter(|p| p.active || p.force_loaded)
                        .map(|p| p.name.clone())
                        .collect(),
                    index: if fresh { s.index.clone() } else { None },
                    mods: s
                        .profile
                        .enabled_mod_folders()
                        .filter_map(|m| m.path.clone().map(|p| (m.name.clone(), p)))
                        .collect(),
                }))
            })?;
            match got {
                Some(input) => return Ok(build_chain(&input)),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    /// `getPapyrusLogging` (read only).
    pub fn get_papyrus_logging(&self) -> AppResult<PapyrusLogging> {
        self.wait_ready();
        Ok(self.papyrus_chain()?.to_api())
    }

    /// Why the logging INIs cannot be changed now (Russian), or `None`.
    fn logging_refusal(&self) -> Option<String> {
        if let Err(e) = self.ensure_not_busy() {
            return Some(e.0);
        }
        if let Ok(Some(pid)) = self.with_session(|s| Ok(s.instance.mo2_process()?)) {
            return Some(format!(
                "Mod Organizer 2 запущен (процесс {pid}). Закройте MO2 — настройки журнала \
                 меняются, только когда он закрыт."
            ));
        }
        for name in crate::launch::GAME_PROCESSES {
            if !self.procs.pids_by_name(name).is_empty() {
                return Some(format!(
                    "Игра запущена ({name}). Закройте её: INI читаются при запуске игры."
                ));
            }
        }
        None
    }

    pub(crate) fn papyrus_plan(&self, chain: &Chain, logging: bool, trace: Option<bool>) -> Planned {
        let want = PapyrusLoggingWant { logging, trace };
        let mut keys: Vec<(&'static str, bool)> = Vec::new();
        if chain.effective(KEY_LOGGING) != Some(logging) {
            keys.push((KEY_LOGGING, logging));
        }
        if let Some(t) = trace
            && chain.effective(KEY_TRACE) != Some(t)
        {
            keys.push((KEY_TRACE, t));
        }
        let mut warnings = Vec::new();
        let mut blocked = self.logging_refusal();
        if keys.is_empty() {
            return Planned {
                plan: PapyrusLoggingPlan {
                    want,
                    action: PapyrusLoggingAction::Nothing,
                    file: None,
                    backup: None,
                    warnings: vec!["Уже так: менять нечего.".into()],
                    blocked: None,
                },
                keys,
                source: None,
            };
        }
        if logging {
            let mut w = "Журнал занимает место: около 22 КБ на запуск и ~435 КБ на каждую загрузку \
                         сейва; при перегрузке Papyrus — до 31 МБ за 40 минут."
                .to_string();
            if chain.log_dir.as_deref().is_some_and(under_onedrive) {
                w.push_str(" Папка журналов лежит в OneDrive, он будет загружаться туда заново.");
            }
            warnings.push(w);
        }
        warnings.push("bEnableProfiling и отладочные данные DXMod не трогает.".into());
        // The newest plugin INI among the deciders: every link after it lacks these keys.
        let plugin = keys
            .iter()
            .filter_map(|(k, _)| chain.decider(k))
            .map(|(i, _)| i)
            .filter(|&i| chain.links[i].kind == PapyrusLoggingKind::PluginIni)
            .max();
        let backup_dir = || {
            self.with_session(|s| Ok(crate::recovery::instance_data_dir(&s.instance)))
                .ok()
                .map(|d| d.join("backups").join("ini"))
        };
        if let Some(i) = plugin {
            let l = chain.links[i].clone();
            let ours = matches!(&l.source, Source::Mod(m) if eq_fold(m, OVERRIDE_MOD));
            if l.source == Source::Overwrite {
                blocked.get_or_insert_with(|| {
                    format!(
                        "{} лежит в папке overwrite: она важнее любого мода, поэтому DXMod не \
                         может перекрыть этот файл своим модом. Перенесите файл в мод или \
                         измените ключи вручную.",
                        l.name()
                    )
                });
            }
            let file = if ours {
                l.file.clone()
            } else {
                chain.mods_dir.join(OVERRIDE_MOD).join(l.name())
            };
            warnings.push(if ours {
                format!(
                    "Меняются только ключи {} в файле мода «{OVERRIDE_MOD}» (это файл DXMod).",
                    keys_text(&keys)
                )
            } else {
                format!(
                    "{} не меняется: DXMod кладёт его копию в свой мод «{OVERRIDE_MOD}» над всеми \
                     модами; в копии меняются только {}. Вернуть — выключить этот мод.",
                    l.whose(),
                    keys_text(&keys)
                )
            });
            return Planned {
                plan: PapyrusLoggingPlan {
                    want,
                    action: PapyrusLoggingAction::OverrideMod,
                    file: Some(file.display().to_string()),
                    backup: Some(
                        "Снимок «Машины времени» (список модов) и копия профиля в dxmod\\backups"
                            .into(),
                    ),
                    warnings,
                    blocked,
                },
                keys,
                source: Some(l),
            };
        }
        let file = find_file_ci(&chain.ini_dir, "SkyrimCustom.ini")
            .unwrap_or_else(|| chain.ini_dir.join("SkyrimCustom.ini"));
        let (action, backup) = if chain.local_settings {
            (
                PapyrusLoggingAction::ProfileIni,
                Some("Снимок «Машины времени» (INI профиля) и копия профиля в dxmod\\backups".to_string()),
            )
        } else if file.is_file() {
            (
                PapyrusLoggingAction::MyGamesIni,
                backup_dir().map(|d| format!("{}\\<время>\\", d.display())),
            )
        } else {
            warnings.push(
                "SkyrimCustom.ini в «Документах» нет: DXMod создаст новый файл, копировать нечего."
                    .into(),
            );
            (PapyrusLoggingAction::MyGamesIni, None)
        };
        Planned {
            plan: PapyrusLoggingPlan {
                want,
                action,
                file: Some(file.display().to_string()),
                backup,
                warnings,
                blocked,
            },
            keys,
            source: None,
        }
    }

    /// `planPapyrusLogging`.
    pub fn plan_papyrus_logging(&self, logging: bool, trace: Option<bool>) -> AppResult<PapyrusLoggingPlan> {
        self.wait_ready();
        let chain = self.papyrus_chain()?;
        Ok(self.papyrus_plan(&chain, logging, trace).plan)
    }

    /// `setPapyrusLogging`: only on the owner's click (the UI shows the plan first).
    pub fn set_papyrus_logging(
        self: &Arc<Self>,
        logging: bool,
        trace: Option<bool>,
    ) -> AppResult<PapyrusLogging> {
        self.wait_ready();
        let chain = self.papyrus_chain()?;
        let planned = self.papyrus_plan(&chain, logging, trace);
        if let Some(b) = &planned.plan.blocked {
            return Err(AppError::new(b.clone()));
        }
        let keys: Vec<(&str, String)> = planned
            .keys
            .iter()
            .map(|(k, v)| (*k, u8::from(*v).to_string()))
            .collect();
        let pairs: Vec<(&str, &str)> = keys.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let title = change_title(&planned.keys);
        match planned.plan.action {
            PapyrusLoggingAction::Nothing => return Ok(chain.to_api()),
            PapyrusLoggingAction::ProfileIni => {
                let file = PathBuf::from(planned.plan.file.clone().unwrap_or_default());
                // One INI writer at a time (the INI tab's saves, a launch's missing keys).
                let _ini = crate::state::lock(&self.ini.write);
                let mut op = self.timeline_op(TimelineEventKind::Manual);
                op.always();
                op.set_title(format!("{title} (SkyrimCustom.ini профиля)"));
                op.set_detail(Some(format!("изменены {}", keys_text(&planned.keys))));
                self.with_session(|s| {
                    self.backup_profile_strict(s, crate::backup::reason::PAPYRUS)
                        .map(|_| ())
                })?;
                write_ini_keys(&file, &pairs)?;
                op.finish();
            }
            PapyrusLoggingAction::MyGamesIni => {
                let file = PathBuf::from(planned.plan.file.clone().unwrap_or_default());
                let _ini = crate::state::lock(&self.ini.write);
                let (inst, profile) =
                    self.with_session(|s| Ok((s.instance.clone(), s.profile.name.clone())))?;
                let backup = crate::recovery::instance_data_dir(&inst)
                    .join("backups")
                    .join("ini")
                    .join(chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string());
                let existed = file.is_file();
                if existed {
                    std::fs::create_dir_all(&backup).map_err(|e| {
                        AppError::new(format!("Не удалось создать {}: {e}", backup.display()))
                    })?;
                    let data = std::fs::read(&file).map_err(|e| {
                        AppError::new(format!("Не удалось прочитать {}: {e}", file.display()))
                    })?;
                    crate::timeline::store::write_durable(
                        &backup.join(file.file_name().unwrap_or_default()),
                        &data,
                    )
                    .map_err(|e| AppError::new(format!("Копия {} не сделана: {e}", file.display())))?;
                }
                write_ini_keys(&file, &pairs)?;
                let detail = if existed {
                    format!(
                        "изменены {}; копия прежнего файла — {}",
                        keys_text(&planned.keys),
                        backup.display()
                    )
                } else {
                    format!(
                        "файла не было, создан новый с {}",
                        keys_text(&planned.keys)
                    )
                };
                self.timeline_note_event(
                    &inst,
                    &profile,
                    &format!("{title} (SkyrimCustom.ini в «Документах»)"),
                    Some(detail),
                );
            }
            PapyrusLoggingAction::OverrideMod => {
                let src = planned
                    .source
                    .clone()
                    .ok_or_else(|| AppError::new("Не найден INI, который нужно перекрыть."))?;
                self.override_mod(&src, &pairs, &title, &planned.keys)?;
            }
        }
        self.log(&format!("papyrus logging: {title} ({:?})", planned.plan.action));
        Ok(self.papyrus_chain()?.to_api())
    }

    fn override_mod(
        self: &Arc<Self>,
        src: &Link,
        pairs: &[(&str, &str)],
        title: &str,
        keys: &[(&'static str, bool)],
    ) -> AppResult<()> {
        let ours = matches!(&src.source, Source::Mod(m) if eq_fold(m, OVERRIDE_MOD));
        let (mods_dir, exists) = self.with_session(|s| {
            Ok((
                s.instance.paths.mods.clone(),
                s.profile
                    .mods
                    .iter()
                    .find(|m| eq_fold(&m.name, OVERRIDE_MOD))
                    .map(|m| m.enabled),
            ))
        })?;
        let dir = mods_dir.join(OVERRIDE_MOD);
        let mut op = self.timeline_op(if exists.is_some() {
            TimelineEventKind::Enable
        } else {
            TimelineEventKind::Install
        });
        op.always();
        op.set_title(format!("{title} через мод «{OVERRIDE_MOD}»"));
        op.set_detail(Some(if ours {
            format!("в файле мода изменены {}", keys_text(keys))
        } else {
            format!(
                "копия {} с {}; вернуть — выключить мод «{OVERRIDE_MOD}»",
                src.who(),
                keys_text(keys)
            )
        }));
        self.with_session(|s| {
            s.instance.ensure_mo2_not_running()?;
            self.backup_profile_strict(s, crate::backup::reason::PAPYRUS).map(|_| ())
        })?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| AppError::new(format!("Не удалось создать {}: {e}", dir.display())))?;
        let target = dir.join(src.name());
        {
            let _ini = crate::state::lock(&self.ini.write);
            let base = std::fs::read(&src.file)
                .map_err(|e| AppError::new(format!("Не удалось прочитать {}: {e}", src.file.display())))?;
            let data = set_ini_keys(&base, "Papyrus", pairs);
            crate::timeline::store::write_durable(&target, &data)
                .map_err(|e| AppError::new(format!("Не удалось записать {}: {e}", target.display())))?;
            verify_ini(&target, pairs)?;
        }
        let meta = dir.join("meta.ini");
        if !meta.is_file() {
            let text = "[General]\r\ngameName=SkyrimSE\r\nmodid=0\r\nversion=1.0\r\n\
                        comments=DXMod: Papyrus logging override (a copy of a plugin INI with only \
                        the logging keys changed)\r\n";
            crate::timeline::store::write_durable(&meta, text.as_bytes())
                .map_err(|e| AppError::new(format!("Не удалось записать {}: {e}", meta.display())))?;
        }
        // The mod enabled at the top of the priority (below the backups MO2 keeps above all).
        self.with_session_mut(|s| {
            s.instance.ensure_mo2_not_running()?;
            let mut profile = s.instance.load_profile(Some(&s.profile.name))?;
            let pos = profile
                .mods
                .iter()
                .position(|m| eq_fold(&m.name, OVERRIDE_MOD))
                .ok_or_else(|| AppError::new(format!("Мод «{OVERRIDE_MOD}» не найден после создания")))?;
            let mut entry = profile.mods.remove(pos);
            entry.enabled = true;
            let at = profile
                .mods
                .iter()
                .rposition(|m| m.kind != ModKind::Backup)
                .map_or(0, |i| i + 1);
            profile.mods.insert(at, entry);
            for (i, m) in profile.mods.iter_mut().enumerate() {
                m.priority = i as u32;
            }
            s.instance.write_modlist(&s.profile.name, &profile.mods)?;
            s.profile = s.instance.load_profile(Some(&s.profile.name))?;
            s.generation += 1;
            s.rebuild_plugins();
            s.ids.assign(OVERRIDE_MOD);
            s.quick
                .insert(fold_case(OVERRIDE_MOD).into_owned(), crate::install::quick_info(&dir));
            s.sizes_done = false;
            Ok(())
        })?;
        op.finish();
        self.events.mods_changed();
        self.request_rebuild();
        self.wait_background(Duration::from_secs(120));
        Ok(())
    }
}

/// Rewrites the keys of `[Papyrus]` in `path` (created when missing) atomically and reads it back.
fn write_ini_keys(path: &Path, pairs: &[(&str, &str)]) -> AppResult<()> {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            return Err(AppError::new(format!(
                "Не удалось прочитать {}: {e}",
                path.display()
            )));
        }
    };
    let out = set_ini_keys(&data, "Papyrus", pairs);
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    crate::timeline::store::write_durable(path, &out)
        .map_err(|e| AppError::new(format!("Не удалось записать {}: {e}", path.display())))?;
    verify_ini(path, pairs)
}

fn verify_ini(path: &Path, pairs: &[(&str, &str)]) -> AppResult<()> {
    let back = std::fs::read(path)
        .map_err(|e| AppError::new(format!("Не удалось перечитать {}: {e}", path.display())))?;
    let m = papyrus_map(&back);
    for (k, v) in pairs {
        let got = m
            .iter()
            .find(|(kk, _)| kk.eq_ignore_ascii_case(k))
            .map(|(_, vv)| vv.as_str());
        if got != Some(*v) {
            return Err(AppError::new(format!(
                "После записи {} ключ {k} не равен {v} — проверьте файл вручную.",
                path.display()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_change_and_the_rest_stays_byte_for_byte() {
        let crlf = b"\xEF\xBB\xBF[Actor]\r\nbUseNavMeshForMovement=0\r\n\r\n[Papyrus]\r\n; a comment\r\nbEnableLogging = 0\r\nbEnableTrace=0\r\nfPostLoadUpdateTimeMS=2000\r\n\r\n[Display]\r\nfGamma=1.0\r\n";
        let out = set_ini_keys(crlf, "Papyrus", &[("bEnableLogging", "1")]);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\u{feff}[Actor]\r\nbUseNavMeshForMovement=0\r\n\r\n[Papyrus]\r\n; a comment\r\nbEnableLogging = 1\r\nbEnableTrace=0\r\nfPostLoadUpdateTimeMS=2000\r\n\r\n[Display]\r\nfGamma=1.0\r\n"
        );
        // A new key goes after the section's last line; LF files stay LF.
        let lf = b"[Papyrus]\nbEnableLogging=1\n\n[General]\nx=1\n";
        let out = set_ini_keys(lf, "Papyrus", &[("bEnableTrace", "0")]);
        assert_eq!(String::from_utf8(out).unwrap(), "[Papyrus]\nbEnableLogging=1\nbEnableTrace=0\n\n[General]\nx=1\n");
        // No section: appended. No final newline (LotD's file): none added after the change.
        let lotd = b"[Papyrus]\r\nbEnableLogging=1\r\nbEnableProfiling=0\r\nbEnableTrace=1\r\nbLoadDebugInformation=0\r\nfPostLoadUpdateTimeMS=2000";
        let out = set_ini_keys(lotd, "Papyrus", &[("bEnableLogging", "0")]);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "[Papyrus]\r\nbEnableLogging=0\r\nbEnableProfiling=0\r\nbEnableTrace=1\r\nbLoadDebugInformation=0\r\nfPostLoadUpdateTimeMS=2000"
        );
        let out = set_ini_keys(b"[Display]\r\nfGamma=1.0\r\n", "Papyrus", &[("bEnableLogging", "1")]);
        assert_eq!(String::from_utf8(out).unwrap(), "[Display]\r\nfGamma=1.0\r\n\r\n[Papyrus]\r\nbEnableLogging=1\r\n");
        let out = set_ini_keys(b"", "Papyrus", &[("bEnableLogging", "1")]);
        assert_eq!(String::from_utf8(out).unwrap(), "[Papyrus]\r\nbEnableLogging=1\r\n");
        assert_eq!(ini_bool(" 1 "), Some(true));
        assert_eq!(ini_bool("false"), Some(false));
        assert_eq!(ini_bool("x"), None);
        let pt = b"[VM Tweaks (Tweaks)]\r\n;comment = x\r\niStackDumpTimeoutMS = 15000\r\nbEnableDebugInformation = true\r\n[Logging Tweaks]\r\nbDisableGetFormFromFileErrorLogs = false\r\nbSummarizeStackDumps = true\r\niMaxOpsPerFrame = 500\r\n";
        let m = pt_map(pt);
        assert_eq!(m.len(), 4, "{m:?}");
        assert_eq!(m.get("iStackDumpTimeoutMS").map(String::as_str), Some("15000"));
    }
}
