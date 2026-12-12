//! Which INI files the tab shows, their ids and facts (design note §3.1, §4.2):
//!
//! - the game INIs of the active profile (`LocalSettings=true`) or of My Games;
//! - every `*.ini` of the virtual Data folder from the conflict index (game Data, the enabled
//!   mods, Overwrite) — each copy of a contested path is a row, the losers say who overrides
//!   them — sorted into plugin INIs (`<active plugin>.ini` at the root), SKSE plugin settings,
//!   MCM, distributor files, ENB / ReShade (`Root\`) and the rest.
//!
//! Ids are stable paths, not generation numbers, so a selection survives an index rebuild:
//! `p|<name>` (profile), `g|<name>` (My Games), `m|<mod>|<rel>`, `o|<rel>` (Overwrite),
//! `d|<rel>` (game Data). `|` cannot be part of a Windows name. An id from the UI is checked:
//! no `..`, no drive or root, an `.ini` name, a mod of the active profile.
//!
//! Facts (encoding, line ends, key count…) are cached by path, size and write time: the index
//! already holds both for every copy, so a warm list reads nothing.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use doryx_core::text::{eq_fold, fold_case};
use doryx_core::{ConflictIndex, OriginKind};
use doryx_insight::ini::{IniDoc, MAX_READ};
use rayon::prelude::*;

use super::Ctx;
use super::model::{IniEncoding, IniFileKind, IniFileRow, IniLineEnd, IniScope};
use crate::error::{AppError, AppResult};
use crate::state::lock;

/// The three game INIs, in the order the game reads them.
pub(crate) const GAME_INIS: [(&str, IniFileKind); 3] = [
    ("Skyrim.ini", IniFileKind::Game),
    ("SkyrimPrefs.ini", IniFileKind::Prefs),
    ("SkyrimCustom.ini", IniFileKind::Custom),
];
/// Distributor files at the Data root (SPID, SWAP, KID, FLM, DESC, ANIO): their own syntax.
const DISTRIBUTORS: [&str; 6] = ["_distr.ini", "_swap.ini", "_kid.ini", "_flm.ini", "_desc.ini", "_anio.ini"];

/// Where a file lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub id: String,
    pub scope: IniScope,
    pub kind: IniFileKind,
    /// Mod folder name (`Mod` scope).
    pub mod_name: Option<String>,
    /// Relative to the mod / Data / Overwrite; the file name for profile and My Games INIs.
    pub rel: String,
    pub path: PathBuf,
}

impl Target {
    pub fn name(&self) -> String {
        Path::new(&self.rel)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.rel.clone())
    }

    /// `SKSE\Plugins\…` or `MCM\Settings\…`: the mod INIs v1 edits.
    pub fn is_mod_config(&self) -> bool {
        let l = fold_case(&self.rel).replace('/', "\\");
        match self.kind {
            IniFileKind::Skse => true,
            IniFileKind::Mcm => l.starts_with("mcm\\settings\\"),
            _ => false,
        }
    }

    /// Russian: whose file this is, for titles («SSEDisplayTweaks.ini мода «SSE Display Tweaks»»).
    pub fn label(&self) -> String {
        let name = self.name();
        match (self.scope, &self.mod_name) {
            (IniScope::Profile, _) => format!("{name} профиля"),
            (IniScope::MyGames, _) => format!("{name} в «Документах»"),
            (IniScope::Mod, Some(m)) => format!("{name} мода «{m}»"),
            (IniScope::Overwrite, _) => format!("{name} из папки overwrite"),
            _ => format!("{name} из файлов игры"),
        }
    }
}

/// The kind of a Data-relative INI path.
pub(crate) fn kind_of(rel: &str, active_stems: &std::collections::HashSet<String>) -> IniFileKind {
    let l = fold_case(rel).replace('/', "\\");
    let parts: Vec<&str> = l.split('\\').collect();
    match parts.as_slice() {
        ["root", ..] => IniFileKind::Enb,
        ["skse", "plugins", _, ..] => IniFileKind::Skse,
        ["mcm", "settings" | "config", _, ..] => IniFileKind::Mcm,
        [one] => {
            if DISTRIBUTORS.iter().any(|d| one.ends_with(d)) {
                IniFileKind::Distributor
            } else if one.strip_suffix(".ini").is_some_and(|s| active_stems.contains(s)) {
                IniFileKind::PluginIni
            } else {
                IniFileKind::Other
            }
        }
        _ => IniFileKind::Other,
    }
}

/// A relative path from the UI that names a file below its folder: no `..`, no root, an INI.
fn safe_rel(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && fold_case(rel).ends_with(".ini")
        && !rel.contains(['/', ':'])
        && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Builds the id of a target.
pub(crate) fn id_of(scope: IniScope, mod_name: Option<&str>, rel: &str) -> String {
    match scope {
        IniScope::Profile => format!("p|{rel}"),
        IniScope::MyGames => format!("g|{rel}"),
        IniScope::Mod => format!("m|{}|{rel}", mod_name.unwrap_or_default()),
        IniScope::Overwrite => format!("o|{rel}"),
        IniScope::GameData => format!("d|{rel}"),
    }
}

fn stale() -> AppError {
    AppError::new("Этого INI больше нет в списке — обновляю его. Выберите файл заново.")
}

/// The target of an id (the file need not exist: callers read it and say so).
pub(crate) fn resolve(ctx: &Ctx, id: &str) -> AppResult<Target> {
    let (tag, rest) = id.split_once('|').ok_or_else(stale)?;
    let (scope, mod_name, rel) = match tag {
        "p" => (IniScope::Profile, None, rest),
        "g" => (IniScope::MyGames, None, rest),
        "o" => (IniScope::Overwrite, None, rest),
        "d" => (IniScope::GameData, None, rest),
        "m" => {
            let (m, r) = rest.split_once('|').ok_or_else(stale)?;
            (IniScope::Mod, Some(m.to_string()), r)
        }
        _ => return Err(stale()),
    };
    if !safe_rel(rel) {
        return Err(stale());
    }
    let (path, kind) = match scope {
        IniScope::Profile | IniScope::MyGames => {
            let (dir, ok) = if scope == IniScope::Profile {
                (&ctx.profile_dir, ctx.local_settings)
            } else {
                (&ctx.my_games, !ctx.local_settings)
            };
            let kind = GAME_INIS.iter().find(|(n, _)| eq_fold(n, rel)).map(|(_, k)| *k);
            let (Some(kind), true, Some(dir)) = (kind, ok, Some(dir).filter(|d| !d.as_os_str().is_empty())) else {
                return Err(stale());
            };
            let path = crate::launch::find_file_ci(dir, rel).unwrap_or_else(|| dir.join(rel));
            (path, kind)
        }
        IniScope::Mod => {
            let m = mod_name.as_deref().unwrap_or_default();
            let dir = ctx
                .mods
                .iter()
                .find(|x| eq_fold(&x.0, m))
                .map(|x| x.1.clone())
                .ok_or_else(stale)?;
            (dir.join(rel), kind_of(rel, &ctx.active_stems))
        }
        IniScope::Overwrite => (ctx.overwrite.join(rel), kind_of(rel, &ctx.active_stems)),
        IniScope::GameData => (ctx.data_dir.join(rel), kind_of(rel, &ctx.active_stems)),
    };
    Ok(Target {
        id: id.to_string(),
        scope,
        kind,
        mod_name: mod_name.map(|m| {
            ctx.mods.iter().find(|x| eq_fold(&x.0, &m)).map_or(m, |x| x.0.clone())
        }),
        rel: rel.to_string(),
        path,
    })
}

/// The target of a file path (an undo names the file it changed).
pub(crate) fn resolve_path(ctx: &Ctx, path: &Path) -> AppResult<Target> {
    let rel_of = |base: &Path| crate::launch::strip_prefix_ci(path, base).map(|r| r.display().to_string());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if ctx.local_settings
        && crate::launch::same_dir(path.parent().unwrap_or(Path::new("")), &ctx.profile_dir)
    {
        return resolve(ctx, &id_of(IniScope::Profile, None, &canonical_game_name(&name)));
    }
    if !ctx.local_settings
        && !ctx.my_games.as_os_str().is_empty()
        && crate::launch::same_dir(path.parent().unwrap_or(Path::new("")), &ctx.my_games)
    {
        return resolve(ctx, &id_of(IniScope::MyGames, None, &canonical_game_name(&name)));
    }
    if let Some(rel) = rel_of(&ctx.overwrite) {
        return resolve(ctx, &id_of(IniScope::Overwrite, None, &rel));
    }
    if let Some(rel) = rel_of(&ctx.mods_dir) {
        let (m, r) = rel.split_once('\\').ok_or_else(stale)?;
        return resolve(ctx, &id_of(IniScope::Mod, Some(m), r));
    }
    if let Some(rel) = rel_of(&ctx.data_dir) {
        return resolve(ctx, &id_of(IniScope::GameData, None, &rel));
    }
    Err(AppError::new(format!("{} не относится к этой сборке.", path.display())))
}

/// `skyrimprefs.ini` → `SkyrimPrefs.ini` (ids use the game's spelling).
fn canonical_game_name(name: &str) -> String {
    GAME_INIS
        .iter()
        .find(|(n, _)| eq_fold(n, name))
        .map_or_else(|| name.to_string(), |(n, _)| n.to_string())
}

/// Reads a file up to [`MAX_READ`]; `Ok(None)` when it is bigger.
pub(crate) fn read_capped(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let len = std::fs::metadata(path)?.len();
    if len > MAX_READ as u64 {
        return Ok(None);
    }
    let data = std::fs::read(path)?;
    Ok((data.len() <= MAX_READ).then_some(data))
}

/// What the list says about a file (from its bytes).
#[derive(Debug, Clone)]
pub(crate) struct Facts {
    pub size: u64,
    pub mtime_ms: i64,
    pub encoding: IniEncoding,
    pub bom: bool,
    pub line_end: IniLineEnd,
    pub keys: u32,
    /// Keys written more than once in their section.
    pub duplicates: u32,
    /// Russian, when the file is read-only by its content (or too big to read).
    pub read_only: Option<String>,
    /// More than one hard link (seen when the facts were read).
    pub linked: bool,
    pub ro_attr: bool,
    /// (section, key, value) for `searchIni`.
    pub entries: Arc<Vec<(String, String, String)>>,
}

/// Facts of bytes.
pub(crate) fn facts_of(data: &[u8], size: u64, mtime_ms: i64) -> Facts {
    let doc = IniDoc::parse(data);
    let entries = doc.entries();
    Facts {
        size,
        mtime_ms,
        encoding: doc.encoding.into(),
        bom: !doc.bom.is_empty(),
        line_end: doc.line_ends().into(),
        keys: entries.len() as u32,
        duplicates: entries.iter().filter(|e| e.occurrences() > 1).count() as u32,
        read_only: doc.read_only.map(|r| r.text().to_string()),
        linked: false,
        ro_attr: false,
        entries: Arc::new(
            entries
                .into_iter()
                .map(|e| (e.section.unwrap_or_default(), e.key, e.value))
                .collect(),
        ),
    }
}

fn mtime_ms_of(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Facts of a file, from the cache when its size and time match (`stamp`, else a stat).
pub(crate) fn facts(cache: &super::FactsCache, path: &Path, stamp: Option<(u64, i64)>) -> Option<Facts> {
    let key = fold_case(&path.to_string_lossy()).into_owned();
    let stamp = match stamp {
        Some(s) => s,
        None => {
            let m = std::fs::metadata(path).ok()?;
            (m.len(), mtime_ms_of(&m))
        }
    };
    if let Some(f) = lock(cache).get(&key)
        && (f.size, f.mtime_ms) == stamp
    {
        return Some(f.clone());
    }
    let f = match read_capped(path) {
        Ok(Some(data)) => {
            let mut f = facts_of(&data, stamp.0, stamp.1);
            if let Ok(st) = doryx_dedup::fsops::stat(path) {
                f.linked = st.nlink > 1;
                f.ro_attr = st.attrs & doryx_dedup::fsops::ATTR_READONLY != 0;
            }
            f
        }
        Ok(None) => Facts {
            size: stamp.0,
            mtime_ms: stamp.1,
            encoding: IniEncoding::Ascii,
            bom: false,
            line_end: IniLineEnd::None,
            keys: 0,
            duplicates: 0,
            read_only: Some("Файл больше 32 МБ — DXMod его не открывает.".into()),
            linked: false,
            ro_attr: false,
            entries: Arc::default(),
        },
        Err(_) => return None,
    };
    lock(cache).insert(key, f.clone());
    Some(f)
}

/// One listed copy before its row is made.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub target: Target,
    pub overridden_by: Option<String>,
    pub stamp: Option<(u64, i64)>,
}

/// Every INI copy of the virtual Data folder (game Data, enabled mods, Overwrite), sorted by
/// path, the winning copy first.
pub(crate) fn data_inis(ctx: &Ctx, index: &ConflictIndex) -> Vec<Listed> {
    let origins = index.origins();
    let who = |o: u32| -> String {
        match origins.get(o as usize) {
            Some(x) if x.kind == OriginKind::Overwrite => "Overwrite".into(),
            Some(x) if x.kind == OriginKind::GameData => "Файлы игры (Data)".into(),
            Some(x) => x.name.clone(),
            None => String::new(),
        }
    };
    let mut out: Vec<Listed> = Vec::new();
    for f in 0..index.file_count() as u32 {
        // 1,26 M names on the owner's build: a byte compare, no allocation.
        let n = index.file_name(f).as_bytes();
        if n.len() < 4 || !n[n.len() - 4..].eq_ignore_ascii_case(b".ini") {
            continue;
        }
        let rel = index.file_rel_path(f);
        if eq_fold(&rel, "meta.ini") {
            continue;
        }
        let providers = index.file_providers(f);
        let metas = index.file_metas(f);
        let Some(&winner) = providers.last() else { continue };
        for (i, &o) in providers.iter().enumerate().rev() {
            let Some(origin) = origins.get(o as usize) else { continue };
            let (scope, mod_name) = match origin.kind {
                OriginKind::GameData => (IniScope::GameData, None),
                OriginKind::Overwrite => (IniScope::Overwrite, None),
                OriginKind::Mod => (IniScope::Mod, Some(origin.name.clone())),
            };
            let kind = kind_of(&rel, &ctx.active_stems);
            out.push(Listed {
                target: Target {
                    id: id_of(scope, mod_name.as_deref(), &rel),
                    scope,
                    kind,
                    mod_name,
                    rel: rel.clone(),
                    path: origin.path.join(&rel),
                },
                overridden_by: (o != winner).then(|| who(winner)),
                stamp: metas.get(i).map(|m| (m.size, m.mtime_ms)),
            });
        }
    }
    out
}

/// The profile (or My Games) INIs that exist.
pub(crate) fn game_files(ctx: &Ctx) -> Vec<Target> {
    let (dir, scope) = if ctx.local_settings {
        (&ctx.profile_dir, IniScope::Profile)
    } else {
        (&ctx.my_games, IniScope::MyGames)
    };
    if dir.as_os_str().is_empty() {
        return Vec::new();
    }
    GAME_INIS
        .iter()
        .filter_map(|(name, kind)| {
            let path = crate::launch::find_file_ci(dir, name)?;
            Some(Target {
                id: id_of(scope, None, name),
                scope,
                kind: *kind,
                mod_name: None,
                rel: name.to_string(),
                path,
            })
        })
        .collect()
}

/// Facts of many copies in parallel (cache first).
pub(crate) fn facts_many(cache: &super::FactsCache, items: &[Listed]) -> Vec<Option<Facts>> {
    items
        .par_iter()
        .map(|l| facts(cache, &l.target.path, l.stamp))
        .collect()
}

/// Why a copy is read-only by what it is (not by its content), or `None` when v1 edits it.
pub(crate) fn kind_refusal(t: &Target, overridden_by: Option<&str>, ctx: &Ctx) -> Option<String> {
    if ctx.test_profile {
        return Some("Открыт служебный профиль DXMod — его INI только для чтения.".into());
    }
    if let Some(w) = overridden_by {
        return Some(format!(
            "Этот файл перекрыт модом «{w}» (его копия стоит выше) — правка здесь в игре не видна."
        ));
    }
    if t.scope == IniScope::GameData {
        return Some(GAME_DATA_READ_ONLY.into());
    }
    match t.kind {
        k if k.is_game() => None,
        IniFileKind::Skse => None,
        IniFileKind::Mcm if t.is_mod_config() => None,
        IniFileKind::Mcm => Some(
            "Стандартные настройки MCM мода: свои значения MCM Helper хранит в MCM\\Settings. Только чтение.".into(),
        ),
        IniFileKind::PluginIni => Some(
            "INI плагина DXMod пока показывает только для чтения: ключи, которые он задаёт, видны в цепочке у INI профиля."
                .into(),
        ),
        IniFileKind::Distributor => {
            Some("Файл раздачи (SPID/KID/SWAP/FLM): это не настройки «ключ=значение». Только чтение.".into())
        }
        IniFileKind::Enb => Some("ENB и ReShade переписывают свои файлы из своего окна — DXMod их только показывает.".into()),
        _ => Some("Только чтение: DXMod правит INI профиля, настройки SKSE-плагинов и MCM.".into()),
    }
}

/// Why the file's bytes or attributes keep it read-only (content, link, attribute).
pub(crate) fn content_refusal(f: &Facts) -> Option<String> {
    if let Some(r) = &f.read_only {
        return Some(r.clone());
    }
    if f.linked {
        return Some(LINKED.into());
    }
    if f.ro_attr {
        return Some(READ_ONLY_ATTR.into());
    }
    None
}

/// Every INI of the game's own `Data` folder (wherever the game lives: «Stock Game» or not).
pub(crate) const GAME_DATA_READ_ONLY: &str = "Файл из папки Data игры: DXMod его только показывает.";
pub(crate) const LINKED: &str =
    "Этот файл общий у нескольких модов («Склад без дублей»). Сначала разделите его в «Складе».";
pub(crate) const READ_ONLY_ATTR: &str =
    "У файла стоит атрибут «Только чтение» — DXMod его не меняет. Снимите атрибут, если хотите править файл.";

/// A row of the list.
pub(crate) fn row(t: &Target, overridden_by: Option<String>, f: Option<&Facts>, ctx: &Ctx, issues: u32) -> IniFileRow {
    let refusal = kind_refusal(t, overridden_by.as_deref(), ctx).or_else(|| match f {
        Some(f) => content_refusal(f),
        None => Some("Файл не читается.".into()),
    });
    let rewritten = t.scope == IniScope::Mod
        && t.mod_name.as_ref().is_some_and(|m| {
            ctx.game_writes
                .contains(&(fold_case(m).into_owned(), fold_case(&t.rel).replace('/', "\\")))
        });
    IniFileRow {
        id: t.id.clone(),
        name: t.name(),
        kind: t.kind,
        scope: t.scope,
        mod_id: t.mod_name.as_deref().and_then(|m| ctx.ids.get(m)),
        mod_name: t.mod_name.clone(),
        rel_path: t.rel.clone(),
        path: t.path.display().to_string(),
        editable: refusal.is_none(),
        read_only_reason: refusal,
        overridden_by,
        rewritten_by_game: rewritten,
        keys: f.map_or(0, |f| f.keys),
        issues: if issues > 0 { issues } else { f.map_or(0, |f| f.duplicates) },
        encoding: f.map_or(IniEncoding::Ascii, |f| f.encoding),
        bom: f.is_some_and(|f| f.bom),
        line_end: f.map_or(IniLineEnd::None, |f| f.line_end),
        size_bytes: f.map_or(0, |f| f.size),
    }
}

/// The learned in-place writes of the game (`dxmod\game-writes.json`): (folded mod, folded rel).
pub(crate) fn game_writes(dxmod: &Path) -> std::collections::HashSet<(String, String)> {
    crate::tryon::writes::load(dxmod)
        .files
        .into_iter()
        .map(|l| (fold_case(&l.mod_name).into_owned(), fold_case(&l.rel).replace('/', "\\")))
        .collect()
}

/// Folded active plugin stems (`legacyofthedragonborn`).
pub(crate) fn active_stems(plugins: &[String]) -> std::collections::HashSet<String> {
    plugins
        .iter()
        .filter_map(|p| Path::new(p).file_stem().map(|s| fold_case(&s.to_string_lossy()).into_owned()))
        .collect()
}

/// The VFS winner of a Data-relative file: (path, origin kind, origin name).
pub(crate) fn winner_of(index: &ConflictIndex, rel: &str) -> Option<(PathBuf, OriginKind, String)> {
    let w = index.who_provides(rel)?;
    let o = index.origins().get(w.winner as usize)?;
    Some((w.physical_path, o.kind, o.name.clone()))
}

/// Group titles (Russian).
pub(crate) fn group_title(kind: IniFileKind) -> &'static str {
    match kind {
        IniFileKind::PluginIni => "INI плагинов (только чтение)",
        IniFileKind::Skse => "Настройки SKSE-плагинов",
        IniFileKind::Mcm => "MCM",
        IniFileKind::Distributor => "Раздачи SPID/KID/SWAP/FLM (только чтение)",
        IniFileKind::Enb => "ENB и ReShade (только чтение)",
        _ => "Другое",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_safe_paths() {
        let stems: std::collections::HashSet<String> = ["legacyofthedragonborn".to_string()].into();
        assert_eq!(kind_of(r"SKSE\Plugins\SSEDisplayTweaks.ini", &stems), IniFileKind::Skse);
        assert_eq!(kind_of(r"skse\plugins\wheeler\controls.ini", &stems), IniFileKind::Skse);
        assert_eq!(kind_of(r"MCM\Settings\Trade & Barter.ini", &stems), IniFileKind::Mcm);
        assert_eq!(kind_of(r"MCM\Config\X\settings.ini", &stems), IniFileKind::Mcm);
        assert_eq!(kind_of("LegacyoftheDragonborn.ini", &stems), IniFileKind::PluginIni);
        assert_eq!(kind_of("Nites_DISTR.ini", &stems), IniFileKind::Distributor);
        assert_eq!(kind_of("Other.ini", &stems), IniFileKind::Other);
        assert_eq!(kind_of(r"Root\enbseries.ini", &stems), IniFileKind::Enb);
        assert_eq!(kind_of(r"Seasons\MainFormSwap_WIN.ini", &stems), IniFileKind::Other);
        assert!(safe_rel(r"SKSE\Plugins\a.ini"));
        assert!(!safe_rel(r"..\a.ini"));
        assert!(!safe_rel(r"C:\a.ini"));
        assert!(!safe_rel(r"\a.ini"));
        assert!(!safe_rel(r"a/b.ini"));
        assert!(!safe_rel(r"a.txt"));
        assert!(!safe_rel(""));
    }
}
