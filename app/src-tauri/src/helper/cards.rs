//! Mod cards («Памятка», design note §7.4): what to remember about a mod after its install —
//! how to start, what to do before uninstalling, a new game, what to rebuild, the version —
//! kept by DXMod in `<instance>\dxmod\mod-cards\<folded mod name>.json` (never in MO2's
//! `meta.ini` notes). Written after a successful install. Mods are renamed and deleted in MO2,
//! so the cards follow at the next install ([`reconcile`]: a card whose folder is gone moves to
//! the one mod installed from the same archive, or is removed); reading a card never writes
//! ([`find`] sees a renamed mod's card before it is moved).

use std::path::{Path, PathBuf};

use doryx_core::text::fold_case;
use doryx_insight::readme::{self, Category, Doc};
use serde::{Deserialize, Serialize};

/// Largest card file.
pub const MAX_CARD_BYTES: usize = 32 << 10;
/// Cards folder inside `<instance>\dxmod`.
pub const CARDS_DIR: &str = "mod-cards";

/// `ModCard` of the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModCard {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub version: Option<String>,
    pub how_to_start: Vec<String>,
    pub before_uninstall: Vec<String>,
    pub new_game: Vec<String>,
    pub rebuild: Vec<String>,
    pub readme: Option<String>,
    pub archive: Option<String>,
    pub saved_at: String,
}

/// The card file: the card plus how to find its mod again after a rename.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CardFile {
    #[serde(flatten)]
    card: ModCard,
    /// `meta.ini` `installationFile` of the mod when the card was written.
    #[serde(default)]
    installation_file: Option<String>,
}

/// `<instance>\dxmod\mod-cards`.
pub fn cards_dir(dxmod_dir: &Path) -> PathBuf {
    dxmod_dir.join(CARDS_DIR)
}

fn card_path(dir: &Path, mod_name: &str) -> PathBuf {
    dir.join(format!("{}.json", fold_case(mod_name)))
}

/// Builds the card of a freshly installed mod from its README documents (the installed folder's
/// first, else the documents the hints read from the archive) and its files.
pub fn build(mod_name: &str, mod_dir: &Path, version: Option<String>, archive: Option<String>, archive_docs: &[Doc]) -> ModCard {
    let files = doryx_insight::list_mod_files(mod_dir);
    // Documents installed with the mod (root and one folder deep).
    let mut docs: Vec<Doc> = Vec::new();
    let mut readme_path: Option<String> = None;
    for (rel, size) in files.iter().filter(|(p, _)| p.matches(['/', '\\']).count() <= 1) {
        let Some(found) = readme::find(rel, *size) else { continue };
        if found.kind != readme::DocKind::Readme {
            continue;
        }
        let Ok(bytes) = std::fs::read(mod_dir.join(rel)) else { continue };
        if let Some(d) = readme::read(rel, &bytes, found) {
            readme_path.get_or_insert_with(|| rel.replace('\\', "/"));
            docs.push(d);
        }
        if docs.len() >= 4 {
            break;
        }
    }
    let source: &[Doc] = if docs.iter().any(|d| !d.sections.is_empty()) { &docs } else { archive_docs };
    let lines = |c: Category| -> Vec<String> {
        source.iter().flat_map(|d| d.of(c).flat_map(|s| s.lines.iter().cloned())).take(12).collect()
    };
    let how_to_start = lines(Category::Start);
    let before_uninstall = lines(Category::Uninstall);
    let mut new_game: Vec<String> = Vec::new();
    for l in source.iter().flat_map(|d| d.sections.iter().flat_map(|s| s.lines.iter())) {
        if readme::is_new_game(l) && !new_game.contains(l) && new_game.len() < 4 {
            new_game.push(l.clone());
        }
    }
    let mut rebuild: Vec<String> = Vec::new();
    let mut add = |t: &str| {
        if !rebuild.iter().any(|r| r == t) {
            rebuild.push(t.to_string());
        }
    };
    for (rel, _) in &files {
        let folded = rel.to_lowercase().replace('/', "\\");
        let name = folded.rsplit('\\').next().unwrap_or(&folded);
        if doryx_insight::regen::patch_path(&folded).is_some() || (folded.starts_with("meshes\\") && name.starts_with("fnis_") && name.ends_with("_list.txt")) {
            add("pandora");
        }
        if folded.starts_with("calientetools\\bodyslide\\slidersets\\") && name.ends_with(".osp") {
            add("bodyslide");
        }
    }
    for d in source {
        for s in d.of(Category::Rebuild) {
            let t = s.lines.join(" ").to_lowercase();
            if t.contains("pandora") || t.contains("nemesis") || t.contains("fnis") || t.contains("behavio") {
                add("pandora");
            } else if t.contains("bodyslide") {
                add("bodyslide");
            } else if t.contains("dyndolod") || t.contains("xlodgen") {
                add("lod");
            } else if t.contains("synthesis") {
                add("synthesis");
            }
        }
    }
    ModCard {
        mod_name: mod_name.to_string(),
        version,
        how_to_start,
        before_uninstall,
        new_game,
        rebuild,
        readme: readme_path,
        archive,
        saved_at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
    }
}

/// Removes one piece of the card: the longest list loses its last line, a single line is
/// halved, a line of at most one character goes; when the lists are empty, the README path,
/// then the archive name, then the rebuild tools. `false` when nothing is left to remove. Every
/// call makes the card strictly smaller, so trimming always ends.
fn trim_once(c: &mut ModCard) -> bool {
    let longest = [&mut c.how_to_start, &mut c.before_uninstall, &mut c.new_game]
        .into_iter()
        .filter(|v| !v.is_empty())
        .max_by_key(|v| (v.iter().map(String::len).sum::<usize>(), v.len()));
    if let Some(v) = longest {
        if v.len() > 1 {
            v.pop();
        } else {
            let n = v[0].chars().count();
            if n <= 1 {
                v.clear();
            } else {
                v[0] = v[0].chars().take(n / 2).collect();
            }
        }
        return true;
    }
    if c.readme.take().is_some() || c.archive.take().is_some() {
        return true;
    }
    if !c.rebuild.is_empty() {
        c.rebuild.clear();
        return true;
    }
    false
}

/// Writes the card (durably), trimming it to stay within [`MAX_CARD_BYTES`]; a card that cannot
/// get small enough (a giant mod name) is refused.
pub fn write(dir: &Path, card: &ModCard, installation_file: Option<String>) -> Result<(), String> {
    let mut file = CardFile { card: card.clone(), installation_file };
    let mut data = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
    // `trim_once` always shrinks the card; the round cap is a second guarantee.
    let mut rounds = 0usize;
    while data.len() > MAX_CARD_BYTES {
        rounds += 1;
        if rounds > 100_000 || !trim_once(&mut file.card) {
            return Err("памятка мода больше 32 КБ".into());
        }
        data = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::timeline::store::write_durable(&card_path(dir, &card.mod_name), &data).map_err(|e| e.to_string())
}

/// The card of `from` follows its folder renamed to `to` (`renameMod`): written under the new
/// name, the old file removed. `Ok(false)`: there was no card.
pub fn rename(dir: &Path, from: &str, to: &str) -> Result<bool, String> {
    let old = card_path(dir, from);
    let Ok(data) = std::fs::read(&old) else {
        return Ok(false);
    };
    let mut f: CardFile = serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", old.display()))?;
    f.card.mod_name = to.to_string();
    write(dir, &f.card, f.installation_file.clone())?;
    if card_path(dir, to) != old {
        std::fs::remove_file(&old).map_err(|e| format!("{}: {e}", old.display()))?;
    }
    Ok(true)
}

/// The card stored under `mod_name`, if any.
pub fn read(dir: &Path, mod_name: &str) -> Option<ModCard> {
    let data = std::fs::read(card_path(dir, mod_name)).ok()?;
    let f: CardFile = serde_json::from_slice(&data).ok()?;
    Some(f.card)
}

/// The card of `mod_name` without writing anything: its own card, else the card of a renamed
/// mod that [`reconcile`] would move to it (exactly one orphan card from its archive and this
/// mod the only candidate), shown under the new name.
pub fn find(dir: &Path, mod_name: &str, mods: &[ModFolder], exists: &dyn Fn(&str) -> bool) -> Option<ModCard> {
    if let Some(c) = read(dir, mod_name) {
        return Some(c);
    }
    let me = mods.iter().find(|m| m.name.eq_ignore_ascii_case(mod_name))?;
    me.installation_file.as_deref().filter(|s| !s.is_empty())?;
    plan_moves(dir, mods, exists).into_iter().find_map(|(_, f, to)| match to {
        Move::To(target) if target.eq_ignore_ascii_case(mod_name) => {
            let mut card = f.card;
            card.mod_name = target;
            Some(card)
        }
        _ => None,
    })
}

/// One mod of the instance for [`reconcile`]: folder name, `installationFile`.
pub struct ModFolder {
    pub name: String,
    pub installation_file: Option<String>,
}

/// What [`reconcile`] does with a card whose mod folder is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Move {
    /// The one mod installed from the same archive, without a card of its own.
    To(String),
    /// No mod from that archive is left (or the ones left have their own cards).
    Remove,
    /// Several mods could be the renamed one: which, cannot be told.
    Keep,
}

/// The orphan cards (mod folder gone) and what to do with each.
fn plan_moves(dir: &Path, mods: &[ModFolder], exists: &dyn Fn(&str) -> bool) -> Vec<(PathBuf, CardFile, Move)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let key = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or(s).to_lowercase();
    let mut orphans: Vec<(PathBuf, CardFile)> = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| !x.eq_ignore_ascii_case("json")) {
            continue;
        }
        let Ok(data) = std::fs::read(&path) else { continue };
        let Ok(f) = serde_json::from_slice::<CardFile>(&data) else { continue };
        if !exists(&f.card.mod_name) {
            orphans.push((path, f));
        }
    }
    let file_of = |f: &CardFile| f.installation_file.as_deref().filter(|s| !s.is_empty()).map(key);
    let mut out = Vec::with_capacity(orphans.len());
    for (path, f) in &orphans {
        let what = match file_of(f) {
            None => Move::Remove,
            Some(inst) => {
                let cardless: Vec<&ModFolder> = mods
                    .iter()
                    .filter(|m| m.installation_file.as_deref().is_some_and(|x| key(x) == inst) && exists(&m.name))
                    .filter(|m| !card_path(dir, &m.name).exists())
                    .collect();
                let rivals = orphans.iter().filter(|(_, o)| file_of(o).as_deref() == Some(inst.as_str())).count();
                match (cardless.as_slice(), rivals) {
                    ([one], 1) => Move::To(one.name.clone()),
                    ([], _) => Move::Remove,
                    _ => Move::Keep,
                }
            }
        };
        out.push((path.clone(), f.clone(), what));
    }
    out
}

/// Keeps the cards in step with the mods folder (called when a card is written, never on a
/// read): a card whose mod folder is gone moves to the mod installed from the same archive only
/// when exactly one such mod is on disk without a card of its own (and no other orphan card
/// comes from that archive); with none it is removed; with several it stays (two installs from
/// one archive: which one was renamed cannot be told). `exists` tells whether a mod folder is on
/// disk. Returns (renamed, removed).
pub fn reconcile(dir: &Path, mods: &[ModFolder], exists: &dyn Fn(&str) -> bool) -> (usize, usize) {
    let mut renamed = 0;
    let mut removed = 0;
    for (path, mut f, what) in plan_moves(dir, mods, exists) {
        match what {
            Move::To(target) => {
                f.card.mod_name = target.clone();
                let Ok(data) = serde_json::to_vec_pretty(&f) else { continue };
                if crate::timeline::store::write_durable(&card_path(dir, &target), &data).is_ok() && std::fs::remove_file(&path).is_ok() {
                    renamed += 1;
                }
            }
            Move::Remove => {
                if std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
            Move::Keep => {}
        }
    }
    (renamed, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dxmod-cards-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn build_write_read_trim_and_reconcile() {
        let base = tmp("unit");
        let m = base.join("mods").join("GMPL - Pet");
        std::fs::create_dir_all(m.join("Nemesis_Engine/mod/pet")).unwrap();
        std::fs::write(m.join("Nemesis_Engine/mod/pet/info.ini"), "name=Pet").unwrap();
        std::fs::write(m.join("README.txt"), "Pet\n\nHOW TO START\n1. Read the book.\n\nNOTES\n- Use it before uninstalling.\n").unwrap();
        let card = build("GMPL - Pet", &m, Some("0.2.7".into()), Some("Pet-v0.2.7.zip".into()), &[]);
        assert_eq!(card.how_to_start, ["1. Read the book."]);
        assert_eq!(card.before_uninstall, ["Use it before uninstalling."]);
        assert_eq!(card.rebuild, ["pandora"]);
        assert_eq!(card.readme.as_deref(), Some("README.txt"));
        let dir = cards_dir(&base.join("dxmod"));
        write(&dir, &card, Some("Pet-v0.2.7.zip".into())).unwrap();
        assert_eq!(read(&dir, "gmpl - pet").unwrap(), card);
        assert!(dir.join("gmpl - pet.json").is_file());
        // Too long: trimmed to 32 KiB.
        let mut big = card.clone();
        big.mod_name = "Big".into();
        big.how_to_start = vec!["x".repeat(20_000), "y".repeat(20_000)];
        write(&dir, &big, None).unwrap();
        assert!(std::fs::metadata(dir.join("big.json")).unwrap().len() as usize <= MAX_CARD_BYTES);
        // Renamed mod: `find` shows the card under the new name without writing; `reconcile`
        // moves it to the mod installed from the same archive; a deleted mod loses its card.
        let mods = vec![ModFolder { name: "Pet Renamed".into(), installation_file: Some("D:/Downloads/Pet-v0.2.7.zip".into()) }];
        let exists = |n: &str| n == "Pet Renamed";
        assert_eq!(find(&dir, "Pet Renamed", &mods, &exists).unwrap().mod_name, "Pet Renamed");
        assert!(dir.join("gmpl - pet.json").is_file() && !dir.join("pet renamed.json").exists(), "a read writes nothing");
        assert_eq!(reconcile(&dir, &mods, &exists), (1, 1));
        assert_eq!(read(&dir, "Pet Renamed").unwrap().mod_name, "Pet Renamed");
        assert!(read(&dir, "GMPL - Pet").is_none() && read(&dir, "Big").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Two mods from one archive: a deleted mod's card goes to neither when both are candidates
    /// (and to none that has its own card); exactly one candidate gets it.
    #[test]
    fn two_installs_from_one_archive() {
        let base = tmp("two");
        let dir = cards_dir(&base.join("dxmod"));
        let card = |name: &str| ModCard {
            mod_name: name.into(),
            version: None,
            how_to_start: vec![format!("start {name}")],
            before_uninstall: Vec::new(),
            new_game: Vec::new(),
            rebuild: Vec::new(),
            readme: None,
            archive: Some("Pack.7z".into()),
            saved_at: "2026-11-19T10:00:00+02:00".into(),
        };
        let inst = Some("Pack.7z".to_string());
        write(&dir, &card("A"), inst.clone()).unwrap();
        // A was renamed or deleted; B and C (no cards) came from the same archive: ambiguous.
        let mods = vec![
            ModFolder { name: "B".into(), installation_file: inst.clone() },
            ModFolder { name: "C".into(), installation_file: inst.clone() },
        ];
        let exists = |n: &str| n == "B" || n == "C";
        assert!(find(&dir, "B", &mods, &exists).is_none() && find(&dir, "C", &mods, &exists).is_none());
        assert_eq!(reconcile(&dir, &mods, &exists), (0, 0));
        assert!(read(&dir, "A").is_some(), "kept while ambiguous");
        // B has its own card: C is the only candidate.
        write(&dir, &card("B"), inst.clone()).unwrap();
        assert_eq!(find(&dir, "C", &mods, &exists).unwrap().how_to_start, ["start A"]);
        assert_eq!(reconcile(&dir, &mods, &exists), (1, 0));
        assert_eq!(read(&dir, "C").unwrap().how_to_start, ["start A"]);
        assert_eq!(read(&dir, "B").unwrap().how_to_start, ["start B"]);
        // Both have cards: a third orphan from the archive is removed.
        write(&dir, &card("D"), inst.clone()).unwrap();
        assert_eq!(reconcile(&dir, &mods, &exists), (0, 1));
        assert!(read(&dir, "D").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The trim loop always ends: untrimmable fields, a list with one empty line.
    #[test]
    fn trimming_always_ends() {
        let base = tmp("trim");
        let dir = cards_dir(&base.join("dxmod"));
        let mut c = ModCard {
            mod_name: "Odd".into(),
            version: None,
            how_to_start: vec![String::new()],
            before_uninstall: vec![String::new()],
            new_game: Vec::new(),
            rebuild: vec!["pandora".into()],
            readme: Some("r".repeat(20_000)),
            archive: Some("a".repeat(20_000)),
            saved_at: "2026-11-19T10:00:00+02:00".into(),
        };
        // Empty lines and a long README path / archive name: trimmed until it fits.
        write(&dir, &c, None).unwrap();
        let back = read(&dir, "Odd").unwrap();
        assert!(back.how_to_start.is_empty() && back.before_uninstall.is_empty() && back.readme.is_none());
        assert!(std::fs::metadata(dir.join("odd.json")).unwrap().len() as usize <= MAX_CARD_BYTES);
        // A name that alone is over 32 KiB cannot fit: refused, no endless loop.
        c.mod_name = "n".repeat(40_000);
        assert_eq!(write(&dir, &c, None).unwrap_err(), "памятка мода больше 32 КБ");
        // A huge single line is halved until it fits.
        let one = ModCard { mod_name: "One".into(), how_to_start: vec!["я".repeat(30_000)], readme: None, archive: None, ..c.clone() };
        write(&dir, &one, None).unwrap();
        assert!(!read(&dir, "One").unwrap().how_to_start[0].is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }
}
