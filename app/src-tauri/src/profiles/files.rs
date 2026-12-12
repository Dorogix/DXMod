//! The files of a profile folder: `settings.ini` flags (every other byte kept), the cheap counts
//! of `listProfiles`, the game INIs a profile gets and the copy of a profile.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use doryx_core::Instance;
use doryx_core::modlist::{ModListPrefix, parse_modlist};
use doryx_core::profile::ProfileSettings;
use doryx_core::text::fold_case;

use crate::api::ProfileInfo;
use crate::launch::find_file_ci;

/// The game INIs of a profile with `LocalSettings`, in the order the game reads them.
pub const GAME_INIS: [&str; 3] = ["Skyrim.ini", "SkyrimPrefs.ini", "SkyrimCustom.ini"];
/// The lists whose newest change is `ProfileInfo.modified`.
const LISTS: [&str; 4] = ["modlist.txt", "plugins.txt", "loadorder.txt", "lockedorder.txt"];
/// A profile's own saves folder (and MO2's name of it while `LocalSaves` was off before 2.x).
pub const SAVES: &str = "saves";
const OLD_SAVES: &str = "_saves";

/// `settings.ini` of a new empty profile (MO2's keys, in the owner's files' order).
pub fn new_settings(local_saves: bool, local_settings: bool, archive_invalidation: bool) -> Vec<u8> {
    format!(
        "[General]\r\nLocalSaves={local_saves}\r\nLocalSettings={local_settings}\r\n\
         AutomaticArchiveInvalidation={archive_invalidation}\r\n"
    )
    .into_bytes()
}

/// `settings.ini` bytes with `[General]` `flags` set (`true` / `false`, as Qt writes a bool):
/// only those lines change, every other byte stays (BOM, line ends, other sections, encoding);
/// a missing key goes after the last key of `[General]`, a file without `[General]` gets it at
/// the top. `Ok(None)` when every flag already has its value; `Err` (Russian) when the INI model
/// cannot edit the file (UTF-16, NUL bytes…).
pub fn set_flags(data: &[u8], flags: &[(&str, bool)]) -> Result<Option<Vec<u8>>, String> {
    use doryx_insight::ini::{Edit, Eol, IniDoc, same_value};
    if data.is_empty() {
        let mut out = String::from("[General]\r\n");
        for (k, v) in flags {
            out.push_str(&format!("{k}={v}\r\n"));
        }
        return Ok(Some(out.into_bytes()));
    }
    let doc = IniDoc::parse(data);
    let todo: Vec<(&str, bool)> = flags
        .iter()
        .copied()
        .filter(|(k, v)| !doc.value("General", k).is_some_and(|now| same_value(&now, &v.to_string())))
        .collect();
    if todo.is_empty() {
        return Ok(None);
    }
    if let Some(r) = doc.read_only {
        return Err(format!("settings.ini профиля: {}", r.text()));
    }
    let has_general = doc
        .sections()
        .iter()
        .any(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("General")));
    if !has_general {
        let eol = if doc.majority_eol() == Eol::Lf { "\n" } else { "\r\n" };
        let body = data.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(data);
        let mut out = data[..data.len() - body.len()].to_vec();
        out.extend_from_slice(format!("[General]{eol}").as_bytes());
        for (k, v) in &todo {
            out.extend_from_slice(format!("{k}={v}{eol}").as_bytes());
        }
        out.extend_from_slice(body);
        return Ok(Some(out));
    }
    let edits: Vec<Edit> = todo
        .iter()
        .map(|(k, v)| Edit::Ensure { section: "General".into(), key: (*k).into(), value: v.to_string() })
        .collect();
    doc.apply(&edits).map(Some).map_err(|e| format!("settings.ini профиля: {e}"))
}

/// The flags of a profile as DXMod's launch reads them (`== true`).
pub fn settings_of(dir: &Path) -> ProfileSettings {
    std::fs::read(dir.join("settings.ini"))
        .map(|d| ProfileSettings::parse(&d))
        .unwrap_or_default()
}

/// Primary plugins the game's Data folder has (always active, never in `plugins.txt`).
pub fn primaries_present(inst: &Instance) -> u32 {
    let present: HashSet<String> = std::fs::read_dir(&inst.game.data_dir)
        .map(|rd| rd.flatten().map(|e| fold_case(&e.file_name().to_string_lossy()).into_owned()).collect())
        .unwrap_or_default();
    inst.game
        .primary_plugins
        .iter()
        .filter(|p| present.contains(fold_case(p).as_ref()))
        .count() as u32
}

fn iso(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// `.ess` files directly in `dir`.
pub fn count_saves(dir: &Path) -> u32 {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".ess"))
                .count() as u32
        })
        .unwrap_or(0)
}

/// `ProfileInfo` of profile `name` read from its files (cheap: the lists are read once, not
/// resolved against the mods folder).
pub fn info(inst: &Instance, name: &str, active: &str, selected: Option<&str>, primaries: u32) -> ProfileInfo {
    let dir = inst.profile_dir(name);
    let settings = settings_of(&dir);
    let local_saves = settings.local_saves == Some(true);
    let enabled_mods = std::fs::read(dir.join("modlist.txt"))
        .map(|d| {
            parse_modlist(&d)
                .into_iter()
                .filter(|l| matches!(l.prefix, ModListPrefix::Enabled | ModListPrefix::Bare))
                .filter(|l| !fold_case(&l.name).ends_with("_separator"))
                .count() as u32
        })
        .unwrap_or(0);
    let code_page = doryx_core::platform::ansi_code_page();
    let listed = std::fs::read(dir.join("plugins.txt"))
        .map(|d| {
            doryx_core::pluginlists::parse_plugins_txt(&d, code_page)
                .into_iter()
                .filter(|p| p.active && !inst.game.is_primary(&p.name))
                .count() as u32
        })
        .unwrap_or(0);
    let modified = LISTS
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f)).ok()?.modified().ok())
        .max()
        .map(iso);
    ProfileInfo {
        name: name.to_string(),
        active: doryx_core::text::eq_fold(name, active),
        mo2_selected: selected.is_some_and(|s| doryx_core::text::eq_fold(s, name)),
        test: crate::state::is_test_profile(name),
        local_saves,
        local_settings: settings.local_settings == Some(true),
        automatic_archive_invalidation: settings.automatic_archive_invalidation == Some(true),
        enabled_mods,
        active_plugins: listed + primaries,
        saves: local_saves.then(|| count_saves(&dir.join(SAVES))),
        modified,
    }
}

/// Copies into `dest` the game INIs it does not have: from the first of `from` that has it (the
/// INIs the game uses now, then My Games), else — as MO2's `GameSkyrimSE::initializeProfile` —
/// `Skyrim.ini` from the game's `Skyrim_Default.ini`, else an empty file. Returns the names
/// written.
pub fn fill_inis(dest: &Path, from: &[PathBuf], game_dir: &Path) -> io::Result<Vec<String>> {
    let mut written = Vec::new();
    for name in GAME_INIS {
        if find_file_ci(dest, name).is_some() {
            continue;
        }
        let src = from.iter().filter(|d| !same_dir(d, dest)).find_map(|d| find_file_ci(d, name));
        match src {
            Some(p) => {
                let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| name.into());
                std::fs::copy(&p, dest.join(&file))?;
                written.push(file);
            }
            None => {
                let default = (name == "Skyrim.ini").then(|| find_file_ci(game_dir, "Skyrim_Default.ini")).flatten();
                match default {
                    Some(d) => {
                        std::fs::copy(&d, dest.join(name))?;
                    }
                    None => std::fs::write(dest.join(name), b"")?,
                }
                written.push(name.to_string());
            }
        }
    }
    Ok(written)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    doryx_core::text::eq_fold(
        &doryx_core::paths::absolute(a).to_string_lossy(),
        &doryx_core::paths::absolute(b).to_string_lossy(),
    )
}

/// Bytes of the files and folders of profile `src` a copy takes (its saves only with `saves`).
pub fn copy_size(src: &Path, saves: bool) -> u64 {
    let mut total = 0u64;
    for e in std::fs::read_dir(src).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if is_saves(&name) && !saves {
                continue;
            }
            total += crate::state::dir_size(&e.path());
        } else if t.is_file() {
            total += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    total
}

fn is_saves(name: &str) -> bool {
    name.eq_ignore_ascii_case(SAVES) || name.eq_ignore_ascii_case(OLD_SAVES)
}

/// Copies profile `src` into the empty folder `dest`, as MO2's `Profile::createPtrFrom` (every
/// file and folder) — except its saves (`saves`, `_saves`), copied only with `saves`.
pub fn copy_profile(src: &Path, dest: &Path, saves: bool) -> io::Result<()> {
    for e in std::fs::read_dir(src)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let t = e.file_type()?;
        if t.is_dir() {
            if is_saves(&name) && !saves {
                continue;
            }
            crate::listedit::copy::copy_tree(&e.path(), &dest.join(&name), &mut |_| {}, None)?;
        } else if t.is_file() {
            std::fs::copy(e.path(), dest.join(&name))?;
        }
    }
    Ok(())
}

/// A new folder next to `profiles` (same volume, never inside it: MO2 would list it as a
/// profile) where a new profile is built before it is renamed in.
pub fn staging_dir(inst: &Instance) -> io::Result<PathBuf> {
    let base = inst.paths.profiles.parent().map(Path::to_path_buf).unwrap_or_else(|| inst.dir.clone());
    let stamp = chrono::Local::now().format("%Y%m%d%H%M%S");
    for n in 0..1000u32 {
        let p = base.join(format!(".dxmod-new-profile-{stamp}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => {
                crate::uninstall::set_hidden(&p);
                return Ok(p);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("нет свободного имени для временной папки профиля"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inis_come_from_the_first_source_then_mo2s_defaults() {
        let d = std::env::temp_dir().join(format!("dxmod-pf-inis-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (dest, own, my_games, game) = (d.join("new"), d.join("own"), d.join("mygames"), d.join("game"));
        for p in [&dest, &own, &my_games, &game] {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(own.join("skyrim.ini"), "own").unwrap();
        std::fs::write(my_games.join("Skyrim.ini"), "mine").unwrap();
        std::fs::write(my_games.join("SkyrimPrefs.ini"), "prefs").unwrap();
        std::fs::write(dest.join("SkyrimCustom.ini"), "kept").unwrap();
        let written = fill_inis(&dest, &[own.clone(), my_games.clone()], &game).unwrap();
        assert_eq!(written, ["skyrim.ini", "SkyrimPrefs.ini"]);
        assert_eq!(std::fs::read_to_string(dest.join("skyrim.ini")).unwrap(), "own");
        assert_eq!(std::fs::read_to_string(dest.join("SkyrimPrefs.ini")).unwrap(), "prefs");
        assert_eq!(std::fs::read_to_string(dest.join("SkyrimCustom.ini")).unwrap(), "kept");
        // Nothing anywhere: Skyrim_Default.ini of the game, else empty files.
        let bare = d.join("bare");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::write(game.join("Skyrim_Default.ini"), "default").unwrap();
        fill_inis(&bare, &[], &game).unwrap();
        assert_eq!(std::fs::read_to_string(bare.join("Skyrim.ini")).unwrap(), "default");
        assert_eq!(std::fs::read_to_string(bare.join("SkyrimPrefs.ini")).unwrap(), "");
        // The destination itself is never a source.
        let again = fill_inis(&own, std::slice::from_ref(&own), &game).unwrap();
        assert_eq!(again, ["SkyrimPrefs.ini", "SkyrimCustom.ini"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn flags_change_only_their_lines() {
        let real = "[General]\r\nLocalSaves=true\r\nLocalSettings=true\r\nAutomaticArchiveInvalidation=false\r\n\r\n\
                    [custom_overwrites]\r\nPandora%20Behaviour%20Engine%2B=Pandora_Output OSTIM\r\n";
        assert_eq!(set_flags(real.as_bytes(), &[("LocalSaves", true), ("LocalSettings", true)]).unwrap(), None);
        let out = set_flags(real.as_bytes(), &[("LocalSaves", false), ("LocalSettings", true)]).unwrap().unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), real.replace("LocalSaves=true", "LocalSaves=false"));
        // LF + BOM, a missing key after the last key of [General], the other bytes kept.
        let lf = "\u{feff}[General]\nLocalSaves=false\n\n[custom_overwrites]\nTool=Вывод, мод\n";
        let out = set_flags(lf.as_bytes(), &[("LocalSaves", true), ("LocalSettings", false)]).unwrap().unwrap();
        let want = "\u{feff}[General]\nLocalSaves=true\nLocalSettings=false\n\n[custom_overwrites]\nTool=Вывод, мод\n";
        assert_eq!(String::from_utf8(out).unwrap(), want);
        // A file the INI model only reads (UTF-8 and ANSI mixed) is refused, not damaged.
        let mixed = b"\xEF\xBB\xBF[General]\nLocalSaves=false\n[custom_overwrites]\nTool=\xc4\xe0\n";
        assert!(set_flags(mixed, &[("LocalSaves", true)]).unwrap_err().starts_with("settings.ini профиля"));
        // No [General]: at the top.
        let out = set_flags(b"[custom_overwrites]\r\nA=B\r\n", &[("LocalSaves", true)]).unwrap().unwrap();
        assert_eq!(out, b"[General]\r\nLocalSaves=true\r\n[custom_overwrites]\r\nA=B\r\n");
        // An empty or missing file: MO2's [General].
        assert_eq!(set_flags(b"", &[("LocalSaves", true), ("LocalSettings", false)]).unwrap().unwrap(), b"[General]\r\nLocalSaves=true\r\nLocalSettings=false\r\n");
        assert_eq!(new_settings(true, false, false), b"[General]\r\nLocalSaves=true\r\nLocalSettings=false\r\nAutomaticArchiveInvalidation=false\r\n");
        let s = ProfileSettings::parse(&new_settings(true, false, false));
        assert_eq!((s.local_saves, s.local_settings, s.automatic_archive_invalidation), (Some(true), Some(false), Some(false)));
        let s = ProfileSettings::parse(&new_settings(false, true, true));
        assert_eq!((s.local_saves, s.local_settings, s.automatic_archive_invalidation), (Some(false), Some(true), Some(true)));
    }
}
