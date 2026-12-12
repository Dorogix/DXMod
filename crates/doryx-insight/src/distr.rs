//! Syntax checks of powerofthree's distribution INIs, following their parsers:
//!
//! * **SPID** `*_DISTR.ini` (Spell Perk Item Distributor 7; source
//!   <https://github.com/powerof3/Spell-Perk-Item-Distributor>, `SPID/src/LookupConfigs.cpp`,
//!   `LookupConfigs.h`, `Parser.h`, `LinkedDistribution.cpp`, `DeathDistribution.cpp`,
//!   `ExclusiveGroups.cpp`): only the lines before the first `[section]` are read (`key =
//!   value`, `CSimpleIni`: a line without `=` is skipped). The key is a form type, exact case:
//!   `Form Spell Perk Item Shout LevSpell Package Outfit Keyword Faction SleepOutfit Skin`,
//!   optionally prefixed `Final`, `Death<Type>`, `[Global]Linked[Final][Death]<Type>`, or
//!   `ExclusiveGroup`. The value is `Form|StringFilters|FormFilters|LevelFilters|Traits|
//!   CountOrIndex|Chance` (at most 7 sections, `|` and `,` may have spaces around them). SPID
//!   refuses the whole line («Failed to parse entry») for an unknown type, too many sections, a
//!   missing form, a level / count / chance that is not a number; it silently ignores unknown
//!   traits (`M F U S C L T D`, each also with `-`).
//! * **KID** `*_KID.ini` (Keyword Item Distributor 3; <https://github.com/powerof3/Keyword-Item-Distributor>,
//!   `src/LookupConfigs.cpp`, `include/Data/EnumDefs.h`): `Keyword = Keyword|Type|Filters|
//!   Traits|Chance`; the type must be one of KID's names, exact case (`Armor`, `Weapon`, `Magic
//!   Effect`, ...) or the line is skipped without a message; a chance that is not a number
//!   makes KID refuse the line.
//! * **BOS** `*_SWAP.ini` (Base Object Swapper; <https://github.com/powerof3/BaseObjectSwapper>,
//!   `src/Manager.cpp`, `src/SwapData.cpp`): entries are whole lines (`SetAllowKeyOnly`) under
//!   `[Forms]`, `[References]`, `[Transforms]` (or conditional `[Forms|...]`); a swap is
//!   `base|swap[|properties|chance]`: without `|` BOS reads past the end of its field list, an
//!   empty swap is «SWAP formID not found».
//!
//! What can only be checked against the plugins' records (an editor ID that does not exist) is
//! not checked. References to plugins (`0x123~Mod.esp`) are collected so the caller can tell
//! which ones are not enabled (harmless: the distributor skips them).

/// Which distributor reads a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Spid,
    Kid,
    Bos,
}

impl Kind {
    /// The kind of an INI by its file name (`*_DISTR.ini`, `*_KID.ini`, `*_SWAP.ini`, any case).
    pub fn of(file_name: &str) -> Option<Kind> {
        let l = file_name.to_ascii_lowercase();
        let stem = l.strip_suffix(".ini")?;
        if stem.ends_with("_distr") {
            Some(Kind::Spid)
        } else if stem.ends_with("_kid") {
            Some(Kind::Kid)
        } else if stem.ends_with("_swap") {
            Some(Kind::Bos)
        } else {
            None
        }
    }

    /// `SPID` / `KID` / `BOS`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Spid => "SPID",
            Kind::Kid => "KID",
            Kind::Bos => "BOS",
        }
    }
}

/// How bad a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// The line is read but part of it cannot work (an unknown trait, a bad character in a
    /// form ID, a line without `=`, a section SPID never reads).
    Warning,
    /// The distributor refuses the whole line.
    Error,
}

/// One problem of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line number.
    pub line: usize,
    pub level: Level,
    /// Russian.
    pub reason: String,
}

/// The result of [`check`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub problems: Vec<Problem>,
    /// `(line, plugin file name)` of every `~Plugin.esp` / plugin-name reference.
    pub plugins: Vec<(usize, String)>,
    /// Distribution lines read.
    pub entries: usize,
}

const SPID_TYPES: [&str; 12] = [
    "Form",
    "Spell",
    "Perk",
    "Item",
    "Shout",
    "LevSpell",
    "Package",
    "Outfit",
    "Keyword",
    "Faction",
    "SleepOutfit",
    "Skin",
];

const SPID_TRAITS: [&str; 16] = [
    "M", "-M", "F", "-F", "U", "-U", "S", "-S", "C", "-C", "L", "-L", "T", "-T", "D", "-D",
];

const KID_TYPES: [&str; 19] = [
    "Armor",
    "Weapon",
    "Ammo",
    "Magic Effect",
    "Potion",
    "Scroll",
    "Location",
    "Ingredient",
    "Book",
    "Misc Item",
    "Key",
    "Soul Gem",
    "Spell",
    "Activator",
    "Flora",
    "Furniture",
    "Race",
    "Talking Activator",
    "Enchantment",
];

/// Shows a value in a message: at most 40 characters.
fn quote(s: &str) -> String {
    let t: String = s.chars().take(40).collect();
    if t.len() < s.len() {
        format!("«{t}…»")
    } else {
        format!("«{t}»")
    }
}

/// `NONE` / empty: an unused section.
fn unused(s: &str) -> bool {
    s.trim().is_empty() || s.trim().eq_ignore_ascii_case("none")
}

/// What `std::stoul` / `stoi` (CLibUtil `string::to_num`) accepts: leading spaces, an optional
/// sign and at least one ASCII digit; anything after the number is ignored. Returns the
/// ignored rest, or `None` when the conversion throws (a full-width digit, a letter...).
fn std_int(s: &str) -> Option<&str> {
    let t = s.trim_start();
    let t = t.strip_prefix(['+', '-']).unwrap_or(t);
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &t[digits..])
}

/// What `std::stof` accepts (`50`, `25.5`, `.5`), with the ignored rest.
fn std_float(s: &str) -> Option<&str> {
    let t = s.trim_start();
    let t = t.strip_prefix(['+', '-']).unwrap_or(t);
    let int = t.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &t[int..];
    let frac = rest
        .strip_prefix('.')
        .map_or(0, |r| r.bytes().take_while(u8::is_ascii_digit).count());
    if int == 0 && frac == 0 {
        return None;
    }
    Some(if rest.starts_with('.') {
        &rest[1 + frac..]
    } else {
        rest
    })
}

/// SPID's `sanitize`: no spaces around `|` and `,`; `Name - Plugin.esp` -> `Name~Plugin.esp`.
fn sanitize(value: &str) -> String {
    let mut v = value.to_string();
    if !v.contains('~')
        && let Some(i) = v.find(" - ")
    {
        v.replace_range(i..i + 3, "~");
    }
    let mut out = String::with_capacity(v.len());
    for part in v
        .split('|')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("|")
        .split(',')
    {
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(part.trim());
    }
    out
}

/// A lowered plugin file name from `0x..~Plugin.esp` or `Plugin.esp`.
fn plugin_ref(token: &str) -> Option<String> {
    let t = token.trim().trim_start_matches(['-', '*']);
    let name = match t.split_once('~') {
        Some((_, p)) => p,
        None => t,
    }
    .trim();
    let l = name.to_ascii_lowercase();
    (l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")).then(|| name.to_string())
}

/// The longest known type name `text` starts with, followed by more letters or digits
/// (`ArmorERAhelmet46` = `Armor` + `ERAhelmet46`): a forgotten separator.
fn glued_prefix(text: &str, types: &[&'static str]) -> Option<&'static str> {
    let l = text.to_ascii_lowercase();
    types
        .iter()
        .filter(|t| {
            let t = t.to_ascii_lowercase();
            l.len() > t.len()
                && l.starts_with(&t)
                && l[t.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
        })
        .max_by_key(|t| t.len())
        .copied()
}

/// What is wrong with a form reference (`0x12AB~Mod.esp`, `0x12AB`, `Mod.esp`, `EditorID`).
fn form_problem(token: &str) -> Option<String> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    let (id, plugin) = match t.split_once('~') {
        Some((a, b)) => (a.trim(), Some(b.trim())),
        None => (t, None),
    };
    if let Some(hex) = id.strip_prefix("0x").or_else(|| id.strip_prefix("0X"))
        && (hex.is_empty() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) || hex.len() > 8)
    {
        // `0x01034D-Dawnguard.esm`, `0x1652B3_Mod.esp`: a wrong separator.
        let digits = hex.bytes().take_while(u8::is_ascii_hexdigit).count();
        if let Some(sep) = hex[digits..].chars().next()
            && digits > 0
            && plugin_ref(&hex[digits + sep.len_utf8()..]).is_some()
        {
            return Some(format!(
                "неверный FormID {}: между номером и плагином нужен «~», а стоит «{sep}»",
                quote(id)
            ));
        }
        return Some(format!("неверный FormID {}", quote(id)));
    }
    // Editor IDs are not judged: plugins may have any text there (spaces, apostrophes), and
    // KID creates keywords it does not find.
    if let Some(p) = plugin
        && plugin_ref(p).is_none()
    {
        return Some(format!(
            "после «~» должно быть имя плагина, а стоит {}",
            quote(p)
        ));
    }
    None
}

/// A line without `=` that starts like a distribution entry (`Outfit 3 0x804~...`): a typo,
/// not a note.
fn looks_like_entry(line: &str, types: &[&str]) -> bool {
    let word: String = line
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    let word = word
        .strip_prefix("Final")
        .or_else(|| word.strip_prefix("Death"))
        .unwrap_or(&word);
    !word.is_empty()
        && (types.iter().any(|t| t.eq_ignore_ascii_case(word))
            || word.eq_ignore_ascii_case("keyword")
            || word.eq_ignore_ascii_case("exclusivegroup"))
}

/// One line of an INI as `CSimpleIni` sees it.
enum Line<'a> {
    Section(&'a str),
    Pair(&'a str, &'a str),
    KeyOnly(&'a str),
}

fn lines(text: &str) -> impl Iterator<Item = (usize, Line<'_>)> {
    text.lines().enumerate().filter_map(|(i, raw)| {
        let l = raw.trim();
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') {
            return None;
        }
        if let Some(rest) = l.strip_prefix('[')
            && let Some(name) = rest.strip_suffix(']')
        {
            return Some((i + 1, Line::Section(name.trim())));
        }
        Some((
            i + 1,
            match l.split_once('=') {
                Some((k, v)) => Line::Pair(k.trim(), v.trim()),
                None => Line::KeyOnly(l),
            },
        ))
    })
}

/// Decodes an INI as UTF-8 (BOM stripped; bad bytes replaced).
fn decode(data: &[u8]) -> String {
    let d = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    String::from_utf8_lossy(d).into_owned()
}

/// Checks one INI of `kind`.
pub fn check(kind: Kind, data: &[u8]) -> Report {
    let text = decode(data);
    let mut r = Report::default();
    match kind {
        Kind::Spid => check_spid(&text, &mut r),
        Kind::Kid => check_kid(&text, &mut r),
        Kind::Bos => check_bos(&text, &mut r),
    }
    r.problems.sort_by_key(|p| p.line);
    r
}

fn push(r: &mut Report, line: usize, level: Level, reason: String) {
    // One problem per line: the worst one.
    if let Some(p) = r.problems.iter_mut().find(|p| p.line == line) {
        if level > p.level {
            p.level = level;
            p.reason = reason;
        }
        return;
    }
    r.problems.push(Problem {
        line,
        level,
        reason,
    });
}

fn collect_plugins(r: &mut Report, line: usize, field: &str) {
    for tok in field.split([',', '+']) {
        if let Some(p) = plugin_ref(tok) {
            r.plugins.push((line, p));
        }
    }
}

fn check_spid(text: &str, r: &mut Report) {
    let mut section: Option<(usize, String)> = None;
    for (n, line) in lines(text) {
        match line {
            Line::Section(name) => {
                if section.is_none() {
                    section = Some((n, name.to_string()));
                }
            }
            Line::KeyOnly(l) => {
                if section.is_none() && looks_like_entry(l, &SPID_TYPES) {
                    push(
                        r,
                        n,
                        Level::Warning,
                        format!("нет знака «=»: SPID пропускает строку {}", quote(l)),
                    );
                }
            }
            Line::Pair("", _) => {} // decoration such as `=======`
            Line::Pair(key, value) => {
                if let Some((at, name)) = &section {
                    if r.problems.iter().all(|p| p.line != *at) {
                        push(
                            r,
                            *at,
                            Level::Warning,
                            format!(
                                "раздел [{name}]: SPID читает только строки до первого раздела, \
                                 всё ниже него не раздаётся"
                            ),
                        );
                    }
                    continue;
                }
                r.entries += 1;
                spid_entry(n, key, value, r);
            }
        }
    }
}

/// The form type of a SPID key, or why it is not one.
fn spid_type(key: &str) -> Result<(), String> {
    if SPID_TYPES.contains(&key) {
        return Ok(());
    }
    if let Some(t) = SPID_TYPES.iter().find(|t| t.eq_ignore_ascii_case(key)) {
        return Err(format!(
            "тип {} записан не тем регистром: SPID различает регистр, нужно «{t}»",
            quote(key)
        ));
    }
    match glued_prefix(key, &SPID_TYPES) {
        Some(t) => Err(format!(
            "SPID не знает тип {}: похоже, после «{t}» пропущен знак «=»",
            quote(key)
        )),
        None => Err(format!("SPID не знает тип {}", quote(key))),
    }
}

fn spid_entry(n: usize, key: &str, value: &str, r: &mut Report) {
    let v = sanitize(value);
    let parts: Vec<&str> = v.split('|').collect();
    let err = |r: &mut Report, why: String| push(r, n, Level::Error, why);
    let warn = |r: &mut Report, why: String| push(r, n, Level::Warning, why);
    if key == "ExclusiveGroup" {
        if parts.len() > 2 {
            err(
                r,
                format!("слишком много разделов «|»: {} из 2", parts.len()),
            );
        } else if unused(parts[0]) || parts.get(1).is_none_or(|f| unused(f)) {
            err(r, "у группы нет имени или списка форм".into());
        }
        if let Some(f) = parts.get(1) {
            collect_plugins(r, n, f);
        }
        return;
    }
    let (linked, rest) = match key
        .strip_prefix("Global")
        .unwrap_or(key)
        .strip_prefix("Linked")
    {
        Some(rest) => (true, rest),
        None => (false, key),
    };
    let rest = rest.strip_prefix("Final").unwrap_or(rest);
    let ty = rest.strip_prefix("Death").unwrap_or(rest);
    if let Err(why) = spid_type(ty) {
        err(r, why);
        return;
    }
    let max = if linked { 4 } else { 7 };
    if parts.len() > max {
        err(
            r,
            format!("слишком много разделов «|»: {} из {max}", parts.len()),
        );
        return;
    }
    let form = parts[0];
    if form.is_empty() {
        err(r, "не указано, что раздавать (первый раздел пуст)".into());
        return;
    }
    if let Some(why) = form_problem(form) {
        warn(r, why);
    }
    collect_plugins(r, n, form);
    if linked {
        let parents = parts.get(1).copied().unwrap_or("");
        if unused(parents) {
            err(r, "у связанной раздачи нет родительских форм".into());
        }
        collect_plugins(r, n, parents);
        check_forms(n, parents, r);
        check_count(n, parts.get(2).copied(), ty, r);
        check_chance(n, parts.get(3).copied(), r);
        return;
    }
    // 1: string filters (names may be in any language): nothing to check.
    if let Some(forms) = parts.get(2) {
        collect_plugins(r, n, forms);
        check_forms(n, forms, r);
    }
    if let Some(levels) = parts.get(3).filter(|l| !unused(l)) {
        for tok in levels.split(',') {
            if !level_ok(tok) {
                err(
                    r,
                    format!(
                        "фильтр уровня {} — не число (нужно «5/20» или «14(50/100)»)",
                        quote(tok)
                    ),
                );
                break;
            }
        }
    }
    if let Some(traits) = parts.get(4).filter(|t| !unused(t))
        && let Some(bad) = traits.split('/').find(|t| !SPID_TRAITS.contains(&t.trim()))
    {
        warn(
            r,
            format!(
                "признак {} SPID не знает и пропускает — фильтр не сработает (можно: M, F, U, \
                     S, C, L, T, D и они же с «-»)",
                quote(bad)
            ),
        );
    }
    check_count(n, parts.get(5).copied(), ty, r);
    check_chance(n, parts.get(6).copied(), r);
}

fn check_forms(n: usize, field: &str, r: &mut Report) {
    if unused(field) {
        return;
    }
    for tok in field.split([',', '+']) {
        let t = tok.trim().trim_start_matches(['-', '*']);
        if let Some(why) = form_problem(t) {
            push(r, n, Level::Warning, why);
            return;
        }
    }
}

/// Only `0x...` FormIDs of a mixed filter field (KID filters also hold names and wildcards).
fn check_form_ids(n: usize, field: &str, r: &mut Report) {
    if unused(field) {
        return;
    }
    for tok in field.split([',', '+']) {
        let t = tok.trim().trim_start_matches(['-', '*']);
        if (t.starts_with("0x") || t.starts_with("0X"))
            && let Some(why) = form_problem(t)
        {
            push(r, n, Level::Warning, why);
            return;
        }
    }
}

/// `5`, `5/20`, `14(50/100)`, `w14(50)`.
fn level_ok(tok: &str) -> bool {
    let t = tok.trim();
    if t.is_empty() {
        return true;
    }
    let range = |s: &str| match s.split_once('/') {
        Some((a, b)) => std_int(a).is_some() && (b.trim().is_empty() || std_int(b).is_some()),
        None => std_int(s).is_some(),
    };
    match t.split_once('(') {
        Some((skill, rest)) => {
            let skill = skill.strip_prefix(['w', 'W']).unwrap_or(skill);
            std_int(skill).is_some() && range(rest.trim_end_matches(')'))
        }
        None => range(t),
    }
}

fn check_count(n: usize, field: Option<&str>, ty: &str, r: &mut Report) {
    let Some(c) = field.filter(|c| !unused(c)) else {
        return;
    };
    let parsed = if ty == "Package" {
        std_int(c)
    } else {
        // `N-M` is a range; a leading `-` is the sign of N.
        let t = c.trim_start();
        match t.get(1..).and_then(|x| x.find('-')).map(|i| i + 1) {
            Some(i) => std_int(&t[..i]).and_then(|_| std_int(&t[i + 1..])),
            None => std_int(t),
        }
    };
    match parsed {
        None => push(
            r,
            n,
            Level::Error,
            format!("количество {} — не число (нужно «3» или «1-5»)", quote(c)),
        ),
        Some(rest) if rest.contains('(') => push(
            r,
            n,
            Level::Warning,
            format!(
                "в разделе количества стоит {}: похоже на фильтр навыка не на своём месте — SPID \
                 возьмёт из него только число, а фильтр не сработает",
                quote(c)
            ),
        ),
        Some(_) => {}
    }
}

fn check_chance(n: usize, field: Option<&str>, r: &mut Report) {
    let Some(c) = field.filter(|c| !unused(c)) else {
        return;
    };
    if std_float(c).is_none() {
        push(
            r,
            n,
            Level::Error,
            format!("шанс {} — не число (нужно «50»)", quote(c)),
        );
    }
}

fn check_kid(text: &str, r: &mut Report) {
    let mut in_section = false;
    for (n, line) in lines(text) {
        match line {
            Line::Section(_) => in_section = true,
            Line::KeyOnly(l) => {
                if !in_section && looks_like_entry(l, &[]) {
                    push(
                        r,
                        n,
                        Level::Warning,
                        format!("нет знака «=»: KID пропускает строку {}", quote(l)),
                    );
                }
            }
            Line::Pair("", _) => {}
            Line::Pair(key, value) => {
                if in_section {
                    continue;
                }
                r.entries += 1;
                let parts: Vec<&str> = value.split('|').map(str::trim).collect();
                if key == "ExclusiveGroup" {
                    if let Some(f) = parts.get(1) {
                        collect_plugins(r, n, f);
                    }
                    continue;
                }
                collect_plugins(r, n, parts[0]);
                if let Some(f) = parts.get(2) {
                    collect_plugins(r, n, f);
                    check_form_ids(n, f, r);
                }
                if parts[0].is_empty() {
                    push(r, n, Level::Warning, "не указано ключевое слово".into());
                } else if let Some(why) = form_problem(parts[0]) {
                    push(r, n, Level::Warning, why);
                }
                match parts.get(1).copied().filter(|t| !t.is_empty()) {
                    None => push(
                        r,
                        n,
                        Level::Warning,
                        "не указан тип предметов: KID пропускает строку без сообщения".into(),
                    ),
                    Some(t) if !KID_TYPES.contains(&t) => {
                        let squash = |s: &str| s.replace(' ', "").to_ascii_lowercase();
                        let hint = KID_TYPES
                            .iter()
                            .find(|k| squash(k) == squash(t))
                            .map(|k| format!(" (нужно ровно «{k}»)"))
                            .or_else(|| {
                                glued_prefix(t, &KID_TYPES).map(|k| {
                                    format!(" — похоже, пропущен разделитель «|» после «{k}»")
                                })
                            })
                            .unwrap_or_default();
                        push(
                            r,
                            n,
                            Level::Warning,
                            format!("KID не знает тип {}{hint}: строка пропускается", quote(t)),
                        );
                    }
                    Some(_) => {}
                }
                if let Some(c) = parts.get(4).filter(|c| !unused(c))
                    && std_float(c).is_none()
                {
                    push(
                        r,
                        n,
                        Level::Error,
                        format!("шанс {} — не число (нужно «50»)", quote(c)),
                    );
                }
            }
        }
    }
}

fn check_bos(text: &str, r: &mut Report) {
    let mut section = String::new();
    for (n, line) in lines(text) {
        let entry = match line {
            Line::Section(name) => {
                section = name.to_string();
                continue;
            }
            Line::Pair(key, _) => key,
            Line::KeyOnly(l) => l,
        };
        r.entries += 1;
        let ty = section.split('|').next().unwrap_or("").trim();
        let parts: Vec<&str> = entry.split('|').map(str::trim).collect();
        collect_plugins(r, n, parts[0]);
        let transforms = ty == "Transforms" || ty == "Properties";
        if !transforms {
            if let Some(s) = parts.get(1) {
                collect_plugins(r, n, s);
            }
            if parts.len() < 2 {
                // `:NOTES`, `----`: the author's notes, BOS skips them.
                if entry.chars().next().is_some_and(char::is_alphanumeric) {
                    push(
                        r,
                        n,
                        Level::Warning,
                        format!(
                            "нет «|»: BOS ждёт «что|на что заменить», а здесь {} — строка \
                             пропускается",
                            quote(entry)
                        ),
                    );
                }
                continue;
            }
            if parts[0].is_empty() {
                push(
                    r,
                    n,
                    Level::Error,
                    "не указано, что заменять (BASE formID not found)".into(),
                );
                continue;
            }
            if parts[1].is_empty() {
                push(
                    r,
                    n,
                    Level::Error,
                    "не указано, на что заменять (SWAP formID not found)".into(),
                );
                continue;
            }
            for f in [parts[0], parts[1]] {
                for tok in f.split(',') {
                    if let Some(why) = form_problem(tok) {
                        push(r, n, Level::Warning, why);
                    }
                }
            }
        } else if let Some(why) = form_problem(parts[0]) {
            push(r, n, Level::Warning, why);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(kind: Kind, text: &str) -> Vec<(usize, Level)> {
        check(kind, text.as_bytes())
            .problems
            .iter()
            .map(|p| (p.line, p.level))
            .collect()
    }

    #[test]
    fn kinds_by_name() {
        assert_eq!(Kind::of("CCE_TAB01_DISTR.ini"), Some(Kind::Spid));
        assert_eq!(Kind::of("foo_kid.INI"), Some(Kind::Kid));
        assert_eq!(Kind::of("Bar_SWAP.ini"), Some(Kind::Bos));
        assert_eq!(Kind::of("Bar_SWAP.txt"), None);
        assert_eq!(Kind::of("distr.ini"), None);
    }

    /// The broken lines of `CCE_TAB01_DISTR.ini` from the TrueAE audit (2026-11-13), as a
    /// synthetic copy.
    #[test]
    fn spid_audit_case() {
        let ini = "\u{feff}; Tops and Bottoms\r\n\
            Outfit = 0x803~CCE_TAB01.esp|NONE|JobJewelerFaction3|NONE|F/-C/-T|NONE|30\r\n\
            Outfit 3 0x804~CCE_TAB01.esp|NONE|JobMerchantFaction|NONE|F|NONE|30\r\n\
            Outfit = 0x805~CCE_TAB01.esp|NONE|JobInnkeeperFaction|NONE|F/3C/-T|NONE|30\r\n\
            Outfit = 0x806~CCE_TAB01.esp|NONE|JobFletcherFaction|NONE|-3/F/-C/-T|NONE|\u{ff13}0\r\n\
            Outfit = 0x807~CCE_TAB01.esp|NONE|ActorTypeNPC|5/\u{ff13}0|F|NONE|30\r\n\
            Outfit = 0x808 ~ CCE_TAB01.esp | NONE | JobHostlerFaction | NONE | M | NONE | 30\r\n\
            Outfi3 = 0x809~CCE_TAB01.esp|NONE|ActorTypeNPC\r\n\
            Outfit = 0x80A~CCE_TAB01.esp|NONE|Fac\u{0441}tion||F|||30|9\r\n\
            spell = 0x80B~Mod.esp\r\n\
            Item = 0x80C~Mod.esp|||||x5|50\r\n\
            Item = 0x80D~Mod.esp|||||1-5|25.5!\r\n\
            Perk = 0xZZ~Mod.esp\r\n\
            ========================================\r\n\
            Spell = 0x82C~Kitty.esl|NONE|0x1F259|NONE|NONE|14(65)|100\r\n\
            Package = AIOHoldTray||0x13373|||3 for 1.8.7\r\n\
            Item = 0x80E~Mod.esp|||||2|50 ; note\r\n\
            ;Outfit 3 is a note\r\n\
            [Section]\r\n\
            Spell = 0x1~Mod.esp\r\n";
        let got = problems(Kind::Spid, ini);
        assert_eq!(
            got,
            [
                (3, Level::Warning),  // no '='
                (4, Level::Warning),  // trait 3C
                (5, Level::Error),    // full-width digit in the chance
                (6, Level::Error),    // full-width digit in the level
                (8, Level::Error),    // unknown type Outfi3
                (9, Level::Error),    // 8 sections
                (10, Level::Error),   // lower-case type
                (11, Level::Error),   // count x5
                (13, Level::Warning), // bad FormID
                (15, Level::Warning), // a skill filter in the count section
                (19, Level::Warning), // a section SPID never reads
            ],
            "{:#?}",
            check(Kind::Spid, ini.as_bytes()).problems
        );
        let r = check(Kind::Spid, ini.as_bytes());
        assert!(
            r.problems[1].reason.contains("3C"),
            "{}",
            r.problems[1].reason
        );
        assert!(r.problems[6].reason.contains("«spell»") || r.problems[6].reason.contains("Spell"));
        assert!(
            r.plugins
                .iter()
                .any(|(l, p)| *l == 2 && p == "CCE_TAB01.esp")
        );
        assert!(
            r.plugins
                .iter()
                .any(|(l, p)| *l == 7 && p == "CCE_TAB01.esp"),
            "spaces around ~"
        );
        assert!(
            r.problems[9].reason.contains("14(65)"),
            "{}",
            r.problems[9].reason
        );
        assert_eq!(r.entries, 14, "the ===== decoration is not an entry");
    }

    #[test]
    fn spid_valid_lines() {
        let ini = "Spell = 0x12345~Skyrim.esm|ActorTypeNPC,*Guard|0x13794~Skyrim.esm+-0x1E~Mod.esp|5/50,14(50/100),w12(20)|M/-U|NONE|50\n\
                   Keyword = MyKeyword|Лидия,Ульфрик|NONE|NONE|F/-C\n\
                   FinalOutfit = 0x800~Mod.esp|||||1|100\n\
                   DeathItem = 0x5ACE4~Skyrim.esm|||||2-4|25\n\
                   LinkedItem = 0x1~Mod.esp|0x2~Mod.esp|3|50\n\
                   GlobalLinkedFinalDeathOutfit = 0x3~Mod.esp|0x2~Mod.esp\n\
                   ExclusiveGroup = Shields|0x1~Mod.esp,0x2~Mod.esp\n\
                   Package = 0x801~Mod.esp|||||0\n\
                   Perk = SomePerk - Mod.esp\n\
                   Item = Gold001|NONE|NONE|NONE|NONE|NONE|NONE\n";
        let r = check(Kind::Spid, ini.as_bytes());
        assert!(r.problems.is_empty(), "{:#?}", r.problems);
        assert_eq!(r.entries, 10);
    }

    #[test]
    fn kid_lines() {
        let ini = "Keyword = ArmorMaterialSteel|Armor|Steel,*CWMapFlagBlue,-0x12~Skyrim.esm|HEAVY|50\n\
                   Keyword = WeapTypeDagger|weapon|Iron\n\
                   Keyword = X|Magic Effect\n\
                   Keyword = Y|Armr\n\
                   Keyword = Z\n\
                   Keyword = W|Book|NONE|NONE|abc\n\
                   ExclusiveGroup = G|A,B\n";
        assert_eq!(
            problems(Kind::Kid, ini),
            [
                (2, Level::Warning),
                (4, Level::Warning),
                (5, Level::Warning),
                (6, Level::Error)
            ]
        );
        let r = check(Kind::Kid, ini.as_bytes());
        assert!(r.problems[0].reason.contains("«Weapon»"));
        let gem = check(Kind::Kid, b"Keyword = X|SoulGem\n");
        assert!(
            gem.problems[0].reason.contains("«Soul Gem»"),
            "{:?}",
            gem.problems
        );
        // ABA_KW-OCF_ARMO_KID.ini:1279 (TrueAE): the type and the filter glued together.
        let glued = check(Kind::Kid, b"Keyword = OCF_HeadTypeHood|ArmorERAhelmet46\n");
        assert!(
            glued.problems[0]
                .reason
                .contains("пропущен разделитель «|» после «Armor»"),
            "{:?}",
            glued.problems
        );
        let glued = check(Kind::Kid, b"Keyword = X|Misc ItemFoo\n");
        assert!(glued.problems[0].reason.contains("после «Misc Item»"));
        let spid = check(Kind::Spid, b"Spell0x12 = 0x12~Skyrim.esm\n");
        assert!(
            spid.problems[0]
                .reason
                .contains("после «Spell» пропущен знак «=»")
        );
        let bos = check(
            Kind::Bos,
            "[Forms]\n0x01034D-Dawnguard.esm|0x2~Mod.esp\n0x1652B3_JK's College.esp|0x3~Mod.esp\n"
                .as_bytes(),
        );
        assert_eq!(bos.problems.len(), 2, "{:?}", bos.problems);
        assert!(bos.problems[0].reason.contains("нужен «~», а стоит «-»"));
        assert!(bos.problems[1].reason.contains("нужен «~», а стоит «_»"));
    }

    #[test]
    fn bos_lines() {
        let ini = "[Forms]\n\
                   0x12345~Skyrim.esm|0x800~Mod.esp\n\
                   TreeAspen01|TreeAspen02,TreeAspen03|NONE|chance(50)\n\
                   0x12345~Skyrim.esm\n\
                   0x12345~Skyrim.esm|\n\
                   :LOCATIONAL SWAPS\n\
                   [Transforms]\n\
                   0x1~Mod.esp|pos(0,0,10)\n\
                   [References]\n\
                   0xZZ~Mod.esp|0x1~Mod.esp\n";
        assert_eq!(
            problems(Kind::Bos, ini),
            [(4, Level::Warning), (5, Level::Error), (10, Level::Warning)]
        );
        let r = check(Kind::Bos, ini.as_bytes());
        assert!(r.plugins.iter().any(|(_, p)| p == "Mod.esp"));
        assert_eq!(r.entries, 7);
    }

    #[test]
    fn numbers_like_std_stoi() {
        assert_eq!(std_int("3 for 1.8.7"), Some(" for 1.8.7"));
        assert_eq!(std_int(" 14(65)"), Some("(65)"));
        assert_eq!(std_int("-5"), Some(""));
        assert_eq!(std_int("\u{ff13}0"), None);
        assert_eq!(std_int("x5"), None);
        assert_eq!(std_float("25.5!"), Some("!"));
        assert_eq!(std_float(".5"), Some(""));
        assert_eq!(std_float("."), None);
        assert!(
            level_ok("5/20") && level_ok("14(50/100)") && level_ok("w12(20)") && level_ok("5/")
        );
        assert!(!level_ok("5/\u{ff13}0") && !level_ok("abc"));
    }
}
