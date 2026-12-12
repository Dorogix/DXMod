//! Advisory checks of INI keys (design note §3.1, §8): duplicates, who overrides a value,
//! the value's type and range, keys the game does not know (only with a close match: a likely
//! typo, or a key of another section), archive names that do not exist, inline comments after
//! strings, and the keys DXMod and MO2 need for a launch. On the owner's INIs the unknown / typo
//! / wrong-section checks find nothing (§1.10).

use std::collections::{HashMap, HashSet};

use doryx_core::text::fold_case;
use doryx_insight::ini::{Entry, number, same_value};
use doryx_insight::ini_hints::{Hint, HintSet};
use doryx_insight::ini_keys::{ValueType, close_match};

use super::chain::{GameInis, LinkFrom};
use super::model::{IniFileKind, IniIssue, IniIssueKind, IniSeverity};

/// Keys DXMod and MO2 write before a launch (`launch.rs` `prepare_profile_files`): (section,
/// key, the value they need).
pub(crate) const PROTECTED: [(&str, &str, &str); 3] = [
    ("Launcher", "bEnableFileSelection", "1"),
    ("General", "sLocalSavePath", "__MO_Saves\\"),
    ("General", "bUseMyGamesDirectory", "1"),
];
pub(crate) const PROTECTED_TEXT: &str = "Этот ключ нужен для запуска через DXMod и MO2 — они допишут его перед игрой.";

/// The protected value of `[section] key`, when it is one of [`PROTECTED`].
pub(crate) fn protected(section: &str, key: &str) -> Option<&'static str> {
    PROTECTED
        .iter()
        .find(|(s, k, _)| s.eq_ignore_ascii_case(section) && k.eq_ignore_ascii_case(key))
        .map(|(_, _, v)| *v)
}

/// The setting names the game knows: from `SkyrimSE.exe`, its default files, the launcher
/// presets and the hint dataset.
#[derive(Debug, Clone, Default)]
pub(crate) struct Known {
    keys: HashSet<(String, String)>,
    /// Folded key → the sections it is known in (as written).
    by_key: HashMap<String, Vec<String>>,
    /// Folded section → its keys (as written).
    by_section: HashMap<String, Vec<String>>,
    /// Names read from the exe (0: the exe was not read; typo checks are then skipped).
    pub from_exe: usize,
}

impl Known {
    pub fn build(exe: &[(String, String)], g: &GameInis, hints: &HintSet) -> Known {
        let mut k = Known { from_exe: exe.len(), ..Known::default() };
        for (s, n) in exe {
            k.add(s, n);
        }
        let docs = g.defaults.iter().map(|(_, d)| d).chain(g.presets.iter().map(|(_, d)| d));
        for d in docs {
            for e in d.keys() {
                if let Some(s) = &e.section {
                    k.add(s, &e.key);
                }
            }
        }
        for h in hints.keys.values() {
            k.add(&h.section, &h.key);
        }
        k
    }

    fn add(&mut self, section: &str, key: &str) {
        let pair = (fold_case(section).into_owned(), fold_case(key).into_owned());
        if self.keys.insert(pair.clone()) {
            self.by_key.entry(pair.1).or_default().push(section.to_string());
            self.by_section.entry(pair.0).or_default().push(key.to_string());
        }
    }

    pub fn knows(&self, section: &str, key: &str) -> bool {
        self.keys.contains(&(fold_case(section).into_owned(), fold_case(key).into_owned()))
    }
}

/// Launcher / MO2 / menu bookkeeping the exe does not name: never «unknown».
fn bookkeeping(section: &str, key: &str) -> bool {
    ["Launcher", "AudioMenu", "NavMesh", "Bethesda.net", "MAIN"].iter().any(|s| s.eq_ignore_ascii_case(section))
        || protected(section, key).is_some()
        || key.eq_ignore_ascii_case("sD3DDevice")
}

fn issue(kind: IniIssueKind, severity: IniSeverity, text: String) -> IniIssue {
    IniIssue { kind, severity, text }
}

/// The type of a key: the dataset's, else its prefix's.
pub(crate) fn value_type(key: &str, hint: Option<&Hint>) -> Option<ValueType> {
    hint.and_then(|h| h.value_type).or_else(|| ValueType::of_key(key))
}

/// The type / range problem of a value of a known game key (Russian), when there is one.
pub(crate) fn type_problem(key: &str, value: &str, hint: Option<&Hint>) -> Option<(IniIssueKind, String)> {
    let t = value_type(key, hint)?;
    if !t.accepts(value) {
        let want = match t {
            ValueType::Bool => "0 или 1",
            ValueType::Int => "целое число",
            ValueType::Uint => "целое число не меньше 0",
            ValueType::Float => "число",
            ValueType::String => "текст",
        };
        return Some((IniIssueKind::Type, format!("Значение «{value}» не подходит для {key}: нужно {want}.")));
    }
    if let (Some((min, max)), Some(v)) = (hint.and_then(|h| h.range), number(value))
        && (v < min || v > max)
    {
        return Some((
            IniIssueKind::Range,
            format!("{key} = {value} вне обычного диапазона {min}…{max} (по проверенной подсказке)."),
        ));
    }
    None
}

/// Everything the checks of one game INI entry need.
pub(crate) struct GameCheck<'a> {
    pub kind: IniFileKind,
    pub g: &'a GameInis,
    pub known: &'a Known,
    /// Folded names of the archives at the Data root (`None`: not known).
    pub archives: Option<&'a HashSet<String>>,
}

/// Issues of an entry of a game INI (`Skyrim.ini`, `SkyrimPrefs.ini`, `SkyrimCustom.ini`).
pub(crate) fn game_issues(c: &GameCheck<'_>, e: &Entry, hint: Option<&Hint>) -> Vec<IniIssue> {
    let mut out = Vec::new();
    let Some(section) = e.section.as_deref() else { return out };
    duplicate(e, section, &mut out);
    // A later profile file has the key.
    let order = [IniFileKind::Game, IniFileKind::Prefs, IniFileKind::Custom];
    let me = order.iter().position(|k| *k == c.kind).unwrap_or(0);
    for later in order.iter().skip(me + 1) {
        if let Some(f) = c.g.file(*later)
            && let Some(v) = c.g.file_value(*later, section, &e.key)
            && !same_value(&v, &e.value)
        {
            out.push(issue(
                IniIssueKind::CustomWins,
                IniSeverity::Warning,
                format!(
                    "Действует: {v} — из {}. Значение в {} ({}) игра не использует.",
                    f.name,
                    c.g.file(c.kind).map_or("этом файле", |x| x.name.as_str()),
                    e.value
                ),
            ));
        }
    }
    if let Some(chain) = c.g.chain(section, &e.key) {
        if let Some(d) = chain.decider()
            && let LinkFrom::Plugin(_) = d.from
        {
            let differs = !same_value(&d.value, &e.value);
            out.push(issue(
                IniIssueKind::PluginOverrides,
                if differs { IniSeverity::Warning } else { IniSeverity::Info },
                format!("Значение задаёт {} ({}): в игре {}. Правка здесь ничего не изменит.", d.file, d.source, d.value),
            ));
        }
        if c.kind == IniFileKind::Prefs {
            // The plugin INIs the rule discards (the winning profile link is uncertain too).
            for l in chain.links.iter().filter(|l| l.uncertain && matches!(l.from, LinkFrom::Plugin(_))) {
                out.push(issue(
                    IniIssueKind::PrefsWins,
                    IniSeverity::Info,
                    format!(
                        "{} тоже задаёт {} ({}), но по описанию STEP значения из SkyrimPrefs.ini важнее INI плагинов. DXMod этого на вашей игре не проверял.",
                        l.file, e.key, l.value
                    ),
                ));
            }
        }
    }
    let known = c.known.knows(section, &e.key);
    if known || hint.is_some() {
        if let Some((kind, text)) = type_problem(&e.key, &e.value, hint) {
            out.push(issue(kind, IniSeverity::Warning, text));
        }
    } else if c.known.from_exe > 0 && !bookkeeping(section, &e.key) {
        let folded = fold_case(&e.key).into_owned();
        if let Some(sections) = c.known.by_key.get(&folded) {
            out.push(issue(
                IniIssueKind::WrongSection,
                IniSeverity::Info,
                format!("Ключ {} игра знает в разделе [{}], а не в [{section}].", e.key, sections.join("], [")),
            ));
        } else if let Some(near) = c
            .known
            .by_section
            .get(fold_case(section).as_ref())
            .and_then(|keys| close_match(&e.key, keys.iter().map(String::as_str)))
        {
            out.push(issue(
                IniIssueKind::MaybeTypo,
                IniSeverity::Info,
                format!("DXMod не знает такого ключа в [{section}]. Похоже на «{near}» — возможна опечатка."),
            ));
        }
    }
    if section.eq_ignore_ascii_case("Archive")
        && (e.key.eq_ignore_ascii_case("sResourceArchiveList") || e.key.eq_ignore_ascii_case("sResourceArchiveList2"))
        && let Some(arch) = c.archives
    {
        for name in e.value.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            if !arch.contains(fold_case(name).as_ref()) {
                out.push(issue(
                    IniIssueKind::MissingArchive,
                    IniSeverity::Info,
                    format!("В списке архивов есть «{name}», но такого файла нет — игра его пропускает."),
                ));
            }
        }
    }
    if value_type(&e.key, hint) == Some(ValueType::String) && e.inline_comment.is_some() {
        out.push(issue(
            IniIssueKind::InlineComment,
            IniSeverity::Info,
            "Комментарий в той же строке может стать частью значения: игра читает строку до конца.".into(),
        ));
    }
    if let Some(need) = protected(section, &e.key)
        && !same_value(need, &e.value)
    {
        out.push(issue(
            IniIssueKind::Protected,
            IniSeverity::Warning,
            format!("Для запуска через DXMod и MO2 здесь нужно {need}, а записано {}.", e.value),
        ));
    }
    out
}

/// Issues of an entry of a plugin INI.
pub(crate) fn plugin_issues(g: &GameInis, me: usize, e: &Entry) -> Vec<IniIssue> {
    let mut out = Vec::new();
    let Some(section) = e.section.as_deref() else { return out };
    duplicate(e, section, &mut out);
    let Some(chain) = g.chain(section, &e.key) else { return out };
    let mine = chain.links.iter().find(|l| l.from == LinkFrom::Plugin(me));
    if mine.is_some_and(|l| l.uncertain) {
        out.push(issue(
            IniIssueKind::PrefsWins,
            IniSeverity::Info,
            format!(
                "{} — ключ SkyrimPrefs.ini: по описанию STEP значения из SkyrimPrefs.ini важнее INI плагинов, это значение, скорее всего, не действует. DXMod этого на вашей игре не проверял.",
                e.key
            ),
        ));
    } else if let Some(d) = chain.decider()
        && d.from != LinkFrom::Plugin(me)
        && matches!(d.from, LinkFrom::Plugin(_))
    {
        out.push(issue(
            IniIssueKind::PluginOverrides,
            if same_value(&d.value, &e.value) { IniSeverity::Info } else { IniSeverity::Warning },
            format!("Значение задаёт {} ({}): в игре {}.", d.file, d.source, d.value),
        ));
    }
    out
}

/// Issues of an entry of a mod INI (SKSE, MCM, others): duplicates only.
pub(crate) fn mod_issues(e: &Entry) -> Vec<IniIssue> {
    let mut out = Vec::new();
    if let Some(s) = e.section.as_deref() {
        duplicate(e, s, &mut out);
    }
    out
}

fn duplicate(e: &Entry, section: &str, out: &mut Vec<IniIssue>) {
    let n = e.occurrences();
    if n < 2 {
        return;
    }
    let differ = e.values.iter().any(|v| !same_value(v, &e.value));
    let times = if n == 2 { "дважды".to_string() } else { format!("{n} раза") };
    out.push(issue(
        IniIssueKind::Duplicate,
        if differ { IniSeverity::Warning } else { IniSeverity::Info },
        format!(
            "Ключ записан {times} (раздел [{section}]{}). Какой из них читает игра, неизвестно — DXMod меняет все.{}",
            if differ { "" } else { ", значения одинаковые" },
            if differ { format!(" Значения: {}.", e.values.join(", ")) } else { String::new() }
        ),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use doryx_insight::ini::IniDoc;

    #[test]
    fn protected_keys_and_types() {
        assert_eq!(protected("launcher", "BENABLEFILESELECTION"), Some("1"));
        assert_eq!(protected("General", "sLanguage"), None);
        assert!(type_problem("bFoo", "2", None).is_some_and(|(k, _)| k == IniIssueKind::Type));
        assert!(type_problem("fFoo", "1.5", None).is_none());
        assert!(type_problem("Foo", "x", None).is_none(), "no type known");
        let e = IniDoc::parse(b"[NavMesh]\r\nfA=1\r\n[NavMesh]\r\nfA=1.0\r\n").entries().remove(0);
        let i = mod_issues(&e);
        assert_eq!((i.len(), i[0].severity), (1, IniSeverity::Info), "{i:?}");
        assert!(i[0].text.contains("дважды"), "{}", i[0].text);
    }

    /// «Значение задаёт {file} ({source})» reads right for a mod, Overwrite and the game's Data;
    /// a SkyrimPrefs key a plugin INI also sets gives one «prefs-wins» issue (the winning
    /// profile link is uncertain too, but it is not «another file»).
    #[test]
    fn override_texts_and_one_prefs_issue() {
        use super::super::chain::{GameFile, PluginFile};
        use super::super::model::IniScope;
        use doryx_core::OriginKind;
        let gf = |kind, name: &str, text: &str| GameFile { kind, scope: IniScope::Profile, name: name.into(), doc: IniDoc::parse(text.as_bytes()) };
        let known = Known::default();
        for (origin, origin_name, want) in [
            (OriginKind::Mod, "Legacy", "Значение задаёт Dawnguard.ini (мод «Legacy»): в игре 1. Правка здесь ничего не изменит."),
            (OriginKind::Overwrite, "Overwrite", "Значение задаёт Dawnguard.ini (папка overwrite): в игре 1. Правка здесь ничего не изменит."),
            (OriginKind::GameData, "Data", "Значение задаёт Dawnguard.ini (папка Data игры): в игре 1. Правка здесь ничего не изменит."),
        ] {
            let mut g = GameInis::default();
            g.files = vec![
                gf(IniFileKind::Game, "Skyrim.ini", "[Papyrus]\r\nbEnableLogging=0\r\n"),
                gf(IniFileKind::Prefs, "SkyrimPrefs.ini", "[Display]\r\nbSAOEnable=1\r\n"),
            ];
            g.plugins = vec![PluginFile {
                name: "Dawnguard.ini".into(),
                path: "Dawnguard.ini".into(),
                origin,
                origin_name: origin_name.into(),
                doc: IniDoc::parse(b"[Papyrus]\r\nbEnableLogging=1\r\n[Display]\r\nbSAOEnable=0\r\n"),
            }];
            g.index();
            let check = GameCheck { kind: IniFileKind::Game, g: &g, known: &known, archives: None };
            let e = g.files[0].doc.entries().remove(0);
            let texts: Vec<String> = game_issues(&check, &e, None)
                .into_iter()
                .filter(|i| i.kind == IniIssueKind::PluginOverrides)
                .map(|i| i.text)
                .collect();
            assert_eq!(texts, [want]);
            let check = GameCheck { kind: IniFileKind::Prefs, ..check };
            let e = g.files[1].doc.entries().remove(0);
            let prefs: Vec<IniIssue> = game_issues(&check, &e, None).into_iter().filter(|i| i.kind == IniIssueKind::PrefsWins).collect();
            assert_eq!(prefs.len(), 1, "{prefs:?}");
            assert!(prefs[0].text.starts_with("Dawnguard.ini тоже задаёт bSAOEnable (0)"), "{}", prefs[0].text);
            let mine = plugin_issues(&g, 0, &g.plugins[0].doc.entries().remove(1));
            assert!(mine.iter().any(|i| i.kind == IniIssueKind::PrefsWins), "{mine:?}");
        }
    }
}
