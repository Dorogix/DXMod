//! The names of try-on saves copied into the real profile by «Оставить» (design §6.1 item 5,
//! §12): the game's own format is kept and only the number changes when it is taken.
//!
//! - A manual save `Save<N>_<fields>.ess` keeps its fields (the character id first: the game
//!   lists a save under its character by that id, PROGRESS 23); `N` stays when no save of the
//!   real folder has that number, else it becomes the next number above every number there (the
//!   game numbers a new save the same way). The header number inside the file is not changed,
//!   like the «Поднять уровень» copies the owner loaded on 16.11.
//! - `Autosave<N>_` / `Quicksave<N>_`: `N` is a slot (0–3), not a number; the kind is kept, the
//!   next free slot is used when this one is taken, and the save is skipped with a note when all
//!   slots are taken.
//! - Any other name is kept when free and skipped otherwise.
//!
//! The `.skse` co-save goes with its save; nothing is ever written over a file.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// `(prefix lower-case, number, fields after "_")` of a game-made name (`Save43_2ABE…`).
fn parts(stem: &str) -> Option<(String, u32, String)> {
    let letters = stem.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let digits = stem[letters..].chars().take_while(|c| c.is_ascii_digit()).count();
    if letters == 0 || digits == 0 {
        return None;
    }
    let rest = &stem[letters + digits..];
    let tail = match rest.strip_prefix('_') {
        Some(t) => t.to_string(),
        None if rest.is_empty() => String::new(),
        None => return None,
    };
    let n: u32 = stem[letters..letters + digits].parse().ok()?;
    Some((stem[..letters].to_ascii_lowercase(), n, tail))
}

/// The `.ess` stems of a folder.
fn stems(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("ess"))
                .then(|| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .flatten()
        })
        .collect()
}

fn free(dir: &Path, stem: &str, taken: &HashSet<String>) -> bool {
    !taken.contains(&stem.to_ascii_lowercase())
        && !dir.join(format!("{stem}.ess")).exists()
        && !dir.join(format!("{stem}.skse")).exists()
}

/// Target names in `real_saves` for the try-on saves `files` (`.ess` file names), in order:
/// `(file, Some(target file name) | None, note)`.
pub fn targets(real_saves: &Path, files: &[String]) -> Vec<(String, Option<String>, Option<String>)> {
    let existing = stems(real_saves);
    let mut used_numbers: HashSet<u32> = existing
        .iter()
        .filter_map(|s| parts(s))
        .filter(|(p, _, _)| p == "save")
        .map(|(_, n, _)| n)
        .collect();
    let mut taken: HashSet<String> = existing.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut out = Vec::new();
    for f in files {
        let stem = Path::new(f).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let target = match parts(&stem) {
            Some((p, n, tail)) if p == "save" => {
                let mut k = n;
                if used_numbers.contains(&k) || !free(real_saves, &stem, &taken) {
                    k = used_numbers.iter().copied().max().unwrap_or(0).max(n) + 1;
                }
                let name = loop {
                    let name = if tail.is_empty() { format!("Save{k}") } else { format!("Save{k}_{tail}") };
                    if !used_numbers.contains(&k) && free(real_saves, &name, &taken) {
                        break name;
                    }
                    k += 1;
                };
                used_numbers.insert(k);
                Some(name)
            }
            Some((p, slot, tail)) if p == "autosave" || p == "quicksave" => {
                let kind = if p == "autosave" { "Autosave" } else { "Quicksave" };
                let slot_taken = |s: u32| {
                    taken.iter().any(|t| parts(t).is_some_and(|(tp, ts, _)| tp == p && ts == s))
                };
                std::iter::once(slot)
                    .chain(0..=3)
                    .filter(|s| !slot_taken(*s))
                    .map(|s| if tail.is_empty() { format!("{kind}{s}") } else { format!("{kind}{s}_{tail}") })
                    .find(|name| free(real_saves, name, &taken))
            }
            _ => free(real_saves, &stem, &taken).then(|| stem.clone()),
        };
        match target {
            Some(t) => {
                taken.insert(t.to_ascii_lowercase());
                out.push((f.clone(), Some(format!("{t}.ess")), None));
            }
            None => out.push((
                f.clone(),
                None,
                Some(format!("«{stem}» не перенесён: в профиле нет свободного имени для такого сохранения.")),
            )),
        }
    }
    out
}

/// Copies `<from_dir>\<file>` (+ its `.skse`) to `<to_dir>\<target>` through a temporary file and
/// a write-through rename that never replaces a file (`MoveFileEx` without `REPLACE_EXISTING`):
/// nothing is ever written over a save. The co-save goes first, so the game never lists the
/// `.ess` without it; when the `.ess` then fails, the co-save is removed again — the one this call
/// wrote or one an interrupted copy left (the same bytes as the try-on's), never another. A
/// target that already holds the same bytes counts as done (a copy finished before a power cut).
pub fn copy_save(from_dir: &Path, file: &str, to_dir: &Path, target: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(to_dir)?;
    let src = from_dir.join(file);
    let dst = to_dir.join(target);
    if !src.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} нет", src.display())));
    }
    let co = Some((src.with_extension("skse"), dst.with_extension("skse"))).filter(|(s, _)| s.is_file());
    let mut ours_co: Option<(PathBuf, PathBuf)> = None;
    for (s, d) in co.into_iter().chain(std::iter::once((src.clone(), dst.clone()))) {
        match copy_one(&s, &d) {
            // Written now, or the same bytes there already: DXMod's copy of the co-save.
            Ok(_) if d != dst => ours_co = Some((s, d)),
            Ok(_) => {}
            Err(e) => {
                // Removed only while it still holds the try-on's bytes.
                if let Some((s, d)) = ours_co.take()
                    && std::fs::read(&d).ok().is_some_and(|b| std::fs::read(&s).is_ok_and(|a| a == b))
                {
                    let _ = std::fs::remove_file(d);
                }
                return Err(e);
            }
        }
    }
    Ok(())
}

/// One file of [`copy_save`]: `Ok(true)` when it was written now, `Ok(false)` when the same bytes
/// were there already.
fn copy_one(s: &Path, d: &Path) -> std::io::Result<bool> {
    if d.exists() {
        if std::fs::read(d)? == std::fs::read(s)? {
            return Ok(false);
        }
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} уже есть", d.display())));
    }
    let tmp = d.with_extension(format!(
        "{}.dxmod-tmp",
        d.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
    ));
    let _ = std::fs::remove_file(&tmp);
    std::fs::copy(s, &tmp)?;
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&tmp) {
        f.sync_all()?;
    }
    // No replace: a file that appeared meanwhile is never overwritten.
    if let Err(e) = crate::timeline::store::durable_rename_dir(&tmp, d) {
        let _ = std::fs::remove_file(&tmp);
        return Err(if d.exists() {
            std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} уже есть", d.display()))
        } else {
            e
        });
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_saves_keep_the_game_format_and_change_only_the_number() {
        let base = std::env::temp_dir().join(format!("dxmod-tryon-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        let w = |p: &Path| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        // The owner's folder: Save42 (Tamriel) and Save43 (the level-up copy, Riverwood).
        w(&real.join("Save42_2ABE283C_0_4C756E61726973_Tamriel_000142_20261116215259_2_1.ess"));
        w(&real.join("Save43_2ABE283C_0_4C756E61726973_RiverwoodRiverwoodTrader_000141_20261117_2_1.ess"));
        w(&real.join("Autosave1_2ABE283C_0_4C756E61726973_Tamriel_000140_20261116_2_1.ess"));
        let try_save = "Save43_2ABE283C_0_4C756E61726973_Tamriel_000150_20261118160000_2_1.ess";
        let t = targets(
            &real,
            &[
                try_save.to_string(),
                "Save44_2ABE283C_0_4C756E61726973_Tamriel_000151_20261118161000_2_1.ess".into(),
                "Autosave1_2ABE283C_0_4C756E61726973_Tamriel_000152_20261118_2_1.ess".into(),
                "Quicksave0_2ABE283C_0_4C756E61726973_Tamriel_000153_20261118_2_1.ess".into(),
            ],
        );
        // Save43 is taken: the next free number, the fields kept.
        assert_eq!(t[0].1.as_deref(), Some("Save44_2ABE283C_0_4C756E61726973_Tamriel_000150_20261118160000_2_1.ess"));
        // Save44 was just given away: 45.
        assert_eq!(t[1].1.as_deref(), Some("Save45_2ABE283C_0_4C756E61726973_Tamriel_000151_20261118161000_2_1.ess"));
        // The autosave slot 1 is taken: slot 0.
        assert_eq!(t[2].1.as_deref(), Some("Autosave0_2ABE283C_0_4C756E61726973_Tamriel_000152_20261118_2_1.ess"));
        assert_eq!(t[3].1.as_deref(), Some("Quicksave0_2ABE283C_0_4C756E61726973_Tamriel_000153_20261118_2_1.ess"));
        // A free number stays.
        let t = targets(&real, &["Save50_X.ess".to_string()]);
        assert_eq!(t[0].1.as_deref(), Some("Save50_X.ess"));
        // All four autosave slots taken: skipped with a note.
        for s in 0..=3 {
            w(&real.join(format!("Autosave{s}_A.ess")));
        }
        let t = targets(&real, &["Autosave2_B.ess".to_string()]);
        assert_eq!(t[0].1, None);
        assert!(t[0].2.as_deref().unwrap().contains("нет свободного имени"));
        // The copy: with its co-save, never over a file.
        let tryon = base.join("tryon");
        w(&tryon.join(try_save));
        std::fs::write(tryon.join(try_save.replace(".ess", ".skse")), "co").unwrap();
        copy_save(&tryon, try_save, &real, "Save44_new.ess").unwrap();
        assert_eq!(std::fs::read_to_string(real.join("Save44_new.skse")).unwrap(), "co");
        copy_save(&tryon, try_save, &real, "Save44_new.ess").unwrap(); // the same bytes: done
        std::fs::write(real.join("Save46_other.ess"), "other").unwrap();
        assert!(copy_save(&tryon, try_save, &real, "Save46_other.ess").is_err());
        assert_eq!(std::fs::read_to_string(real.join("Save46_other.ess")).unwrap(), "other");
        assert!(!real.join("Save46_other.skse").exists(), "the co-save it wrote is removed again");
        // A co-save already there with other bytes: the save is not copied at all.
        std::fs::write(real.join("Save47_x.skse"), "someone else's co-save").unwrap();
        assert!(copy_save(&tryon, try_save, &real, "Save47_x.ess").is_err());
        assert!(!real.join("Save47_x.ess").exists());
        assert_eq!(std::fs::read_to_string(real.join("Save47_x.skse")).unwrap(), "someone else's co-save");
        // A co-save an interrupted copy left (the try-on's bytes) is removed when the save fails
        // again (here its temporary file cannot be made).
        std::fs::write(real.join("Save49_y.skse"), "co").unwrap();
        std::fs::create_dir_all(real.join("Save49_y.ess.dxmod-tmp")).unwrap();
        assert!(copy_save(&tryon, try_save, &real, "Save49_y.ess").is_err());
        assert!(!real.join("Save49_y.skse").exists(), "the orphan co-save DXMod wrote is removed");
        assert!(!real.join("Save49_y.ess").exists());
        std::fs::remove_dir_all(real.join("Save49_y.ess.dxmod-tmp")).unwrap();
        // No temporary files left behind.
        assert!(std::fs::read_dir(&real).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".dxmod-tmp")));
        // A name whose co-save is there without its save is not used: the next number.
        let t = targets(&real, &["Save47_x.ess".to_string()]);
        assert_eq!(t[0].1.as_deref(), Some("Save48_x.ess"), "{t:?}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
