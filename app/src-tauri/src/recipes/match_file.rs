//! «Рецепты», stage C: which file of its Nexus page a linked mod means (pure; the contract's rules,
//! the first that fits):
//! 1. the user's pick;
//! 2. the file id the build knows;
//! 3. the archive's name: a file's archive name, else its `sqid` as the last word (the Nexus app's
//!    names), else its upload time as the last part (the site's names);
//! 4. the name and the version read from the archive's name (one file's; of several, the only one
//!    that is neither archived nor old);
//! 5. the version, a guess: one file only has it; of several, the only one that is neither archived
//!    nor old. The mod's own version (`meta.ini`; MO2's date versions say nothing), then the one in
//!    the archive's name.
//!
//! A known file id the page does not list is the known file gone: only its archive's name (rule 3)
//! may still find it, a mere version never replaces it («removed»). An archive name of another
//! page says nothing for rules 4 and 5. Nothing at all to go by: the user picks.
//!
//! A file Nexus gives by a storage path instead of an archive name (newer uploads) is found by its
//! id, sqid or upload time only. A file gone or not found gets a suggestion, never applied by
//! itself: the newest current file of its title (each title's own version aside) newer than it,
//! else none; when its title is not known, the page's only current MAIN file.
//!
//! The number of a second download («… (1).7z») is left out of the archive's name.
//! Versions are compared without a leading «v», in lower case; when no file has that spelling,
//! without MO2's padding too (`1.6.4.0` = `1.6.4`, `4.4.0-RC3` = `4.4.0.rc3`). Names: case and
//! separators aside.

use doryx_core::text::eq_fold;
use doryx_install::archive::layout::parse_archive_name;
use doryx_nexus::recipe_check::{FileKind, PageFile};
use doryx_nexus::text::is_date_version;
use doryx_nexus::translations::names::normalize_version;

use crate::api::{RecipeCheckState as State, RecipeFoundHow as How};
use crate::ru;

pub const NOTE_GUESS: &str = "Файл найден по версии: проверьте, что это он.";
/// The archive's name carries an upload's own mark, no file of the page has it.
pub const NOTE_OTHER_UPLOAD: &str = "По имени архива файла на странице нет: автор мог загрузить его заново.";
pub const NOTE_ARCHIVED: &str = "Автор убрал файл в архив: на странице мода его больше нет. На бесплатном аккаунте его, скорее всего, не скачать.";
pub const NOTE_OLD: &str = "Файл среди старых версий страницы: скачать его ещё можно.";
pub const NOTE_REMOVED: &str = "Файл помечен на Nexus удалённым: скачать его, скорее всего, нельзя.";
pub const NOTE_NO_CLUE: &str = "В сборке не записаны ни версия, ни имя архива этого мода: выберите файл, который у вас стоит.";
pub const NOTE_NO_FILES: &str = "На странице мода нет ни одного файла.";

const FILES: [&str; 3] = ["файл", "файла", "файлов"];
const FIT: [&str; 3] = ["Подходит", "Подходят", "Подходят"];
/// Versions named in a note.
const MAX_VERSIONS: usize = 4;

/// What the build knows about a mod's file.
#[derive(Debug, Clone, Copy, Default)]
pub struct Want<'a> {
    /// The mod's page.
    pub page: i64,
    /// The file the user picked.
    pub picked: Option<i64>,
    pub file_id: Option<i64>,
    /// The archive's name.
    pub archive: Option<&'a str>,
    /// `meta.ini` `version`.
    pub version: Option<&'a str>,
}

/// The answer: indexes into the page's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub state: State,
    pub how: Option<How>,
    pub file: Option<usize>,
    /// The files that fit, the one found first, then the newest first.
    pub fitting: Vec<usize>,
    /// File id: what could be taken instead of one that is gone or not found.
    pub suggested: Option<i64>,
    /// Russian.
    pub notes: Vec<String>,
}

/// The state of a file by its place on the page.
pub fn state_of(kind: FileKind) -> State {
    match kind {
        FileKind::Old => State::Old,
        FileKind::Archived => State::Archived,
        FileKind::Removed => State::Removed,
        FileKind::Main | FileKind::Update | FileKind::Optional | FileKind::Misc | FileKind::Other => {
            State::Ok
        }
    }
}

/// Neither archived / removed nor an old version.
fn current(f: &PageFile) -> bool {
    !f.kind.is_gone() && f.kind != FileKind::Old
}

/// The newer file first.
pub fn newest_first(a: &PageFile, b: &PageFile) -> std::cmp::Ordering {
    b.date.cmp(&a.date).then(b.file_id.cmp(&a.file_id))
}

// ------------------------------------------------------------------------------ names, versions

/// Lower case, runs of anything but letters and digits as one space.
fn plain_name(s: &str) -> String {
    let lower = s.to_lowercase();
    lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (plain_name(a), plain_name(b));
    !a.is_empty() && a == b
}

/// Without a leading «v», lower case.
fn plain_version(v: &str) -> String {
    let t = v.trim();
    t.strip_prefix(['v', 'V']).unwrap_or(t).trim().to_lowercase()
}

/// [`plain_version`] without what MO2 adds (`1.6.4.0`, the `f` of `f5.02`) and with every
/// separator as a dot.
fn loose_version(v: &str) -> String {
    let p = plain_version(v);
    let p = match p.strip_prefix('f') {
        Some(rest) if rest.starts_with(|c: char| c.is_ascii_digit()) => rest,
        _ => &p,
    };
    normalize_version(
        &p.split(['-', '_', ' ', '+', '.'])
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("."),
    )
}

/// The files of version `v` (the same spelling, else the same without padding), newest first.
fn of_version(files: &[PageFile], v: &str) -> Vec<usize> {
    let by = |same: &dyn Fn(&str) -> bool| -> Vec<usize> {
        (0..files.len())
            .filter(|&i| files[i].version.as_deref().is_some_and(same))
            .collect()
    };
    let plain = plain_version(v);
    if plain.is_empty() {
        return Vec::new();
    }
    let hits = by(&|x| plain_version(x) == plain);
    if !hits.is_empty() {
        return sorted(files, hits);
    }
    let loose = loose_version(v);
    if loose.is_empty() {
        return Vec::new();
    }
    sorted(files, by(&|x| loose_version(x) == loose))
}

fn sorted(files: &[PageFile], mut hits: Vec<usize>) -> Vec<usize> {
    hits.sort_by(|&a, &b| newest_first(&files[a], &files[b]));
    hits
}

// ------------------------------------------------------------------------------ the archive's name

/// A file name without its extension.
fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && (1..=5).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()) => s,
        _ => name,
    }
}

/// The Nexus app's time word: «2026-08-21T17-31Z».
fn is_app_time(word: &str) -> bool {
    let b = word.as_bytes();
    b.len() >= 17 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' && b[b.len() - 1] == b'Z'
}

/// The upload time a site's name ends with: «…-1700000000».
fn site_time(name: &str) -> Option<i64> {
    let (_, t) = stem(name).rsplit_once('-')?;
    ((9..=11).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()))
        .then(|| t.parse().ok())
        .flatten()
}

/// Whether the name ends with the word `sqid`: after the app's time word any, else only a long one
/// (an ordinary last word is no id).
fn ends_with_sqid(name: &str, sqid: &str) -> bool {
    let mut words = stem(name).rsplit(' ');
    let (last, before) = (words.next().unwrap_or(""), words.next());
    !sqid.is_empty() && last == sqid && (before.is_some_and(is_app_time) || (sqid.len() >= 6 && before.is_some()))
}

/// The name carries the mark of one upload (the app's or the site's).
fn is_marked(name: &str) -> bool {
    site_time(name).is_some() || stem(name).rsplit(' ').nth(1).is_some_and(is_app_time)
}

/// A second download's name, «… (1).7z», without its number.
fn without_copy_number(name: &str) -> String {
    let s = stem(name);
    let bare = s
        .strip_suffix(')')
        .and_then(|x| x.rsplit_once('('))
        .filter(|(_, n)| (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
        .map(|(x, _)| x.trim_end())
        .filter(|x| !x.is_empty());
    match bare {
        Some(x) => format!("{x}{}", &name[s.len()..]),
        None => name.to_string(),
    }
}

/// Rule 3: the files the archive's name names.
fn by_archive(files: &[PageFile], archive: &str) -> Vec<usize> {
    let by = |same: &dyn Fn(&PageFile) -> bool| -> Vec<usize> {
        (0..files.len()).filter(|&i| same(&files[i])).collect()
    };
    let bare = without_copy_number(archive);
    // A storage path (`c4/5f/44/…`) is no archive name: such files are found by sqid or time only.
    for name in [archive, &bare] {
        let exact = by(&|f| f.archive_name().is_some_and(|u| eq_fold(u, name)));
        if !exact.is_empty() {
            return sorted(files, exact);
        }
    }
    let sqid = by(&|f| f.sqid.as_deref().is_some_and(|s| ends_with_sqid(&bare, s)));
    if !sqid.is_empty() {
        return sorted(files, sqid);
    }
    match site_time(&bare) {
        // The number in the file's own name differs from its upload time now and then.
        Some(t) => sorted(
            files,
            by(&|f| f.date == Some(t) || f.archive_name().and_then(site_time) == Some(t)),
        ),
        None => Vec::new(),
    }
}

// ------------------------------------------------------------------------------ the rules

/// What the rules 2–5 say.
enum Auto {
    Found { how: How, file: usize, hits: Vec<usize> },
    Choose(Vec<usize>),
    /// The known file id is not on the page.
    Removed,
    NotFound,
}

/// The only one of `hits` that is neither archived nor old.
fn only_current(files: &[PageFile], hits: &[usize]) -> Option<usize> {
    let mut c = hits.iter().copied().filter(|&i| current(&files[i]));
    let one = c.next()?;
    c.next().is_none().then_some(one)
}

fn several(files: &[PageFile], hits: &[usize]) -> String {
    let same = hits
        .first()
        .and_then(|&i| files[i].version.as_deref())
        .filter(|v| hits.iter().all(|&i| files[i].version.as_deref() == Some(v)));
    format!(
        "{} {}{}: выберите, какой стоит у вас.",
        ru::plural(hits.len(), FIT),
        ru::count(hits.len(), FILES),
        same.map(|v| format!(" версии {v}")).unwrap_or_default()
    )
}

/// «Таких файлов на странице N: взят единственный …»
fn the_only_current(n: usize) -> String {
    format!(
        "Таких файлов на странице {n}: взят единственный, который не в архиве и не среди старых. Проверьте, что это он."
    )
}

/// The versions the page has, newest first: «2.3, 2.1».
fn versions_note(files: &[PageFile], asked: Option<&str>) -> String {
    let mut order: Vec<&PageFile> = files.iter().filter(|f| !f.kind.is_gone()).collect();
    order.sort_by(|a, b| newest_first(a, b));
    let mut list: Vec<&str> = Vec::new();
    for v in order.iter().filter_map(|f| f.version.as_deref()) {
        if !list.contains(&v) {
            list.push(v);
        }
    }
    let shown = list[..list.len().min(MAX_VERSIONS)].join(", ");
    let have = match list.len() {
        0 => String::new(),
        n if n > MAX_VERSIONS => format!(": есть {shown} и ещё {}", n - MAX_VERSIONS),
        _ => format!(": есть {shown}"),
    };
    match asked {
        Some(v) => format!("На странице нет файла версии {v}{have}."),
        None => format!("На странице нет файла с таким именем архива{have}."),
    }
}

fn auto(want: &Want<'_>, files: &[PageFile], notes: &mut Vec<String>) -> Auto {
    // 2. The known file id.
    if let Some(id) = want.file_id
        && let Some(i) = files.iter().position(|f| f.file_id == id)
    {
        return Auto::Found { how: How::FileId, file: i, hits: vec![i] };
    }
    let archive = want.archive.map(str::trim).filter(|a| !a.is_empty());
    let bare = archive.map(without_copy_number);
    let parsed = bare
        .as_deref()
        .map(parse_archive_name)
        .filter(|(_, id, _)| id.is_none_or(|i| i == want.page));
    let marked = bare.as_deref().is_some_and(is_marked);
    let own_version = want
        .version
        .map(str::trim)
        .filter(|v| !v.is_empty() && !is_date_version(v));
    let archive_version = parsed
        .as_ref()
        .and_then(|(_, _, v)| v.as_deref())
        .filter(|v| !v.trim().is_empty());
    // 3. The archive's name.
    let hits = archive.map(|a| by_archive(files, a)).unwrap_or_default();
    if !hits.is_empty() {
        if let Some(id) = want.file_id {
            notes.push(format!(
                "Файла с номером {id} из сборки на странице нет: файл найден по имени архива."
            ));
        }
        let mut one = (hits.len() == 1).then(|| hits[0]);
        if one.is_none() {
            // The same name several times: the version tells them apart, else the place.
            for v in [archive_version, own_version].into_iter().flatten() {
                let of: Vec<usize> = of_version(files, v).into_iter().filter(|i| hits.contains(i)).collect();
                if let [i] = of[..] {
                    one = Some(i);
                    break;
                }
            }
        }
        if one.is_none()
            && let Some(i) = only_current(files, &hits)
        {
            notes.push(the_only_current(hits.len()));
            one = Some(i);
        }
        return match one {
            Some(file) => Auto::Found { how: How::ArchiveName, file, hits },
            None => {
                notes.push(several(files, &hits));
                Auto::Choose(hits)
            }
        };
    }
    if let Some(id) = want.file_id {
        notes.push(format!(
            "Файла с номером {id}, который стоит у вас, среди файлов страницы больше нет."
        ));
        return Auto::Removed;
    }
    // 4. The name and the version of the archive's name.
    if let (Some((name, _, _)), Some(v)) = (parsed.as_ref(), archive_version) {
        let hits: Vec<usize> = of_version(files, v)
            .into_iter()
            .filter(|&i| same_name(&files[i].name, name))
            .collect();
        if let Some(file) = match hits[..] {
            [i] => Some(i),
            [] => None,
            _ => only_current(files, &hits).inspect(|_| notes.push(the_only_current(hits.len()))),
        } {
            if marked {
                notes.push(NOTE_OTHER_UPLOAD.into());
            }
            return Auto::Found { how: How::NameVersion, file, hits };
        }
        if !hits.is_empty() {
            notes.push(several(files, &hits));
            return Auto::Choose(hits);
        }
    }
    // 5. The version.
    for v in [own_version, archive_version].into_iter().flatten() {
        let hits = of_version(files, v);
        let one = match hits[..] {
            [] => continue,
            [file] => Some((file, NOTE_GUESS.to_string())),
            _ => only_current(files, &hits)
                .map(|file| (file, format!("Файл найден по версии. {}", the_only_current(hits.len())))),
        };
        let Some((file, note)) = one else {
            notes.push(several(files, &hits));
            return Auto::Choose(hits);
        };
        if marked {
            notes.push(NOTE_OTHER_UPLOAD.into());
        }
        notes.push(note);
        return Auto::Found { how: How::Version, file, hits };
    }
    if files.is_empty() {
        notes.push(NOTE_NO_FILES.into());
        return Auto::NotFound;
    }
    if archive.is_none() && own_version.is_none() {
        notes.push(NOTE_NO_CLUE.into());
        return Auto::Choose(Vec::new());
    }
    notes.push(versions_note(files, own_version.or(archive_version)));
    Auto::NotFound
}

/// A title as [`plain_name`] words, its file's own version taken out: «Papyrus Tweaks 4.1.1» of
/// version 4.1.1 → «papyrus tweaks». The version's words must stand together (a leading «v» on
/// either side aside; the last such place counts); a title without them stays whole. `None`:
/// nothing is left — no title.
fn title_key(title: &str, version: Option<&str>) -> Option<String> {
    let plain = plain_name(title);
    let words: Vec<&str> = plain.split(' ').filter(|w| !w.is_empty()).collect();
    let version = version.map(|v| plain_name(&plain_version(v))).unwrap_or_default();
    let v: Vec<&str> = version.split(' ').filter(|w| !w.is_empty()).collect();
    let at = (!v.is_empty() && v.len() <= words.len())
        .then(|| {
            (0..=words.len() - v.len()).rev().find(|&i| {
                (words[i] == v[0] || words[i].strip_prefix('v') == Some(v[0]))
                    && words[i + 1..i + v.len()] == v[1..]
            })
        })
        .flatten();
    let rest: Vec<&str> = match at {
        Some(i) => words[..i].iter().chain(&words[i + v.len()..]).copied().collect(),
        None => words,
    };
    (!rest.is_empty()).then(|| rest.join(" "))
}

/// Two files' titles name the same thing: the same words, or the same words once each title's own
/// version is taken out.
fn same_title(a: &str, a_version: Option<&str>, b: &str, b_version: Option<&str>) -> bool {
    same_name(a, b)
        || title_key(a, a_version).is_some_and(|k| title_key(b, b_version) == Some(k))
}

/// What a gone or not found file is: its title and version (as the page or its archive's name
/// tells), when it uploaded, its id.
#[derive(Debug, Clone, Copy, Default)]
struct Gone<'a> {
    title: Option<&'a str>,
    version: Option<&'a str>,
    date: Option<i64>,
    file_id: Option<i64>,
}

/// What could be taken instead (only a suggestion): with a title, the newest current file of the
/// same title that is newer than the gone one (none of that title: none); without one, the page's
/// only current MAIN file. Current: main, update, optional, misc or another kind; never old,
/// archived or removed.
fn suggest(files: &[PageFile], gone: Gone<'_>) -> Option<i64> {
    let mut current: Vec<&PageFile> = files
        .iter()
        .filter(|f| self::current(f) && Some(f.file_id) != gone.file_id)
        .collect();
    current.sort_by(|a, b| newest_first(a, b));
    match gone.title.filter(|t| !plain_name(t).is_empty()) {
        Some(t) => current
            .iter()
            .find(|f| {
                same_title(&f.name, f.version.as_deref(), t, gone.version)
                    && gone.date.is_none_or(|g| f.date.is_some_and(|d| d > g))
            })
            .map(|f| f.file_id),
        None => {
            let mut mains = current.iter().filter(|f| f.kind == FileKind::Main);
            let one = mains.next()?;
            mains.next().is_none().then_some(one.file_id)
        }
    }
}

/// Which file of `files` the mod means.
pub fn match_file(want: &Want<'_>, files: &[PageFile]) -> Match {
    let picked = want
        .picked
        .and_then(|id| files.iter().position(|f| f.file_id == id));
    let mut notes = Vec::new();
    let found = auto(want, files, &mut notes);
    let place = |i: usize, notes: &mut Vec<String>| {
        let state = state_of(files[i].kind);
        match state {
            State::Old => notes.push(NOTE_OLD.into()),
            State::Archived => notes.push(NOTE_ARCHIVED.into()),
            State::Removed => notes.push(NOTE_REMOVED.into()),
            _ => {}
        }
        state
    };
    let first = |i: usize, hits: &[usize]| -> Vec<usize> {
        std::iter::once(i).chain(hits.iter().copied().filter(|&h| h != i)).collect()
    };
    let hits: &[usize] = match &found {
        Auto::Found { hits, .. } | Auto::Choose(hits) => hits,
        Auto::Removed | Auto::NotFound => &[],
    };
    // 1. The user's pick (what the rules find stays among the options).
    if let Some(i) = picked {
        let mut notes = Vec::new();
        let state = place(i, &mut notes);
        return Match {
            state,
            how: Some(How::User),
            file: Some(i),
            fitting: first(i, hits),
            suggested: None,
            notes,
        };
    }
    if let Some(id) = want.picked {
        notes.insert(
            0,
            format!("Выбранного файла (номер {id}) нет среди файлов страницы: выбор не учтён."),
        );
    }
    match found {
        Auto::Found { how, file, hits } => {
            let state = place(file, &mut notes);
            let f = &files[file];
            let gone = Gone {
                title: Some(&f.name),
                version: f.version.as_deref(),
                date: f.date,
                file_id: Some(f.file_id),
            };
            let suggested = matches!(state, State::Archived | State::Removed)
                .then(|| suggest(files, gone))
                .flatten();
            Match {
                state,
                how: Some(how),
                file: Some(file),
                fitting: first(file, &hits),
                suggested,
                notes,
            }
        }
        Auto::Choose(hits) => Match {
            state: State::Choose,
            how: None,
            file: None,
            fitting: hits,
            suggested: None,
            notes,
        },
        gone => {
            // The known file's title, version and upload, as far as its archive's name (of this
            // page) tells.
            let bare = want.archive.map(without_copy_number);
            let told = bare
                .as_deref()
                .map(parse_archive_name)
                .filter(|(_, id, _)| *id == Some(want.page));
            let known = Gone {
                title: told.as_ref().map(|(name, _, _)| name.as_str()),
                version: told.as_ref().and_then(|(_, _, v)| v.as_deref()),
                date: told.as_ref().and(bare.as_deref()).and_then(site_time),
                file_id: None,
            };
            Match {
                state: if matches!(gone, Auto::Removed) { State::Removed } else { State::NotFound },
                how: None,
                file: None,
                fitting: Vec::new(),
                suggested: suggest(files, known),
                notes,
            }
        }
    }
}

#[cfg(test)]
mod tests;
