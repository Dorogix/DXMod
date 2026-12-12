//! «Коллекции Nexus» E4: a collection's binary patches (`docs\notes\collections-import-design.md`
//! §8d п. 1) applied to a mod's folder right after it is built — in the install's staging folder,
//! before it is renamed into the mods folder and before the profile is laid out (as Vortex, which
//! patches on `did-install-mod`, before the deployment). A cut in the middle leaves only the
//! staging folder, which «Продолжить» makes again from the archive: a file is never patched twice.
//!
//! Each patch (`path` → the CRC-32 of the file the author patched, its `.diff` in the recipe):
//! - the mod's file is found without regard to case, `\` and `/` alike;
//! - no `.diff` in the recipe, no such file, a path leading out of the mod, a CRC-32 that is no
//!   number, a damaged patch: «не применён» with the reason, the file unchanged;
//! - the file's CRC-32 is not the author's (another version or variant of the mod): skipped with
//!   the reason (Vortex only logs it), the file as installed;
//! - the archive is a newer file than the recipe names (policy latest / prefer): every patch of the
//!   mod is skipped — the author patched another file;
//! - else BSDIFF40 ([`doryx_install::bspatch`]) writes `<file>.dxmod-patch` beside it, which then
//!   replaces the file (the original is never half-written).

use std::io::Read;
use std::path::{Path, PathBuf};

use doryx_core::text::eq_fold;
use doryx_install::bspatch::{self, MAX_PATCH};
use serde::{Deserialize, Serialize};

use super::Zip;
use crate::recipes::read::{self, PatchIn};
use crate::timeline::store::durable_rename;

/// The temp file of a patched file, beside it.
pub const TEMP_SUFFIX: &str = ".dxmod-patch";
pub const OTHER_FILE: &str = "файл не тот, что правил автор (другая версия мода) — оставлен как есть";
pub const NEWER_FILE: &str = "файл новее того, что правил автор — оставлен как есть";
pub const NO_FILE: &str = "в моде нет этого файла (другой выбор при установке или другая версия)";
pub const NO_DIFF: &str = "в коллекции нет файла патча";
pub const BAD_PATH: &str = "путь в коллекции ведёт за пределы мода";

/// What became of one patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PatchState {
    Applied,
    /// The file is not the one the author patched.
    Skipped,
    /// The file or the patch is missing, or the patch is damaged.
    Failed,
}

/// One patch of a step (`Step.patches`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PatchJ {
    /// The path inside the mod, as the collection names it.
    pub file: String,
    pub state: PatchState,
    /// Why it was skipped or not applied (Russian).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl PatchJ {
    fn of(p: &PatchIn, state: PatchState, reason: Option<String>) -> PatchJ {
        PatchJ {
            file: p.path.clone(),
            state,
            reason,
        }
    }
}

/// The file `rel` (`/`-separated, safe) of `root`, each part found without regard to case (as
/// spelled on the disk: a patched file keeps its name).
fn find_ci(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    for c in rel.split('/') {
        let mut found = None;
        for e in std::fs::read_dir(&at).ok()?.flatten() {
            let n = e.file_name();
            let n = n.to_string_lossy();
            if n == c {
                found = Some(e.path());
                break;
            }
            if found.is_none() && eq_fold(&n, c) {
                found = Some(e.path());
            }
        }
        at = found?;
    }
    at.is_file().then_some(at)
}

/// The `.diff` entry of the recipe copied to `to` (at most [`MAX_PATCH`] bytes).
fn extract(z: &mut Zip, entry: &str, to: &Path) -> Result<(), String> {
    let e = z
        .by_name(entry)
        .map_err(|e| read::damaged(&format!("файл «{entry}» не читается ({e})")))?;
    if e.size() > MAX_PATCH {
        return Err(format!("файл патча слишком большой ({} байт)", e.size()));
    }
    let mut out = std::fs::File::create(to).map_err(|e| format!("файл патча не записан: {e}"))?;
    std::io::copy(&mut e.take(MAX_PATCH + 1), &mut out).map_err(|e| read::damaged(&format!("файл «{entry}» не распакован ({e})")))?;
    Ok(())
}

/// Applies `patches` to the mod folder `dir` (see the module docs); `newer`: the archive is a
/// newer file than the recipe names. `work`: a folder for the `.diff` being applied.
pub(super) fn apply(dir: &Path, patches: &[PatchIn], z: &mut Zip, newer: bool, work: &Path) -> Vec<PatchJ> {
    let diff_tmp = work.join("patch.diff");
    let out = patches.iter().map(|p| one(dir, p, z, newer, &diff_tmp)).collect();
    let _ = std::fs::remove_file(&diff_tmp);
    out
}

fn one(dir: &Path, p: &PatchIn, z: &mut Zip, newer: bool, diff_tmp: &Path) -> PatchJ {
    use PatchState::{Applied, Failed, Skipped};
    let failed = |why: String| PatchJ::of(p, Failed, Some(why));
    if newer {
        return PatchJ::of(p, Skipped, Some(NEWER_FILE.into()));
    }
    let Some(rel) = doryx_install::archive::paths::sanitize(&p.path).ok().flatten().map(|s| s.path) else {
        return failed(BAD_PATH.into());
    };
    let Some(entry) = p.diff.as_deref() else {
        return failed(NO_DIFF.into());
    };
    let Some(file) = find_ci(dir, &rel) else {
        return failed(NO_FILE.into());
    };
    let Some(want) = bspatch::parse_crc(&p.crc32) else {
        return failed(format!("запись автора повреждена: CRC-32 «{}»", p.crc32));
    };
    match bspatch::file_crc32(&file) {
        Ok(crc) if crc == want => {}
        Ok(_) => return PatchJ::of(p, Skipped, Some(OTHER_FILE.into())),
        Err(e) => return failed(format!("файл не прочитан: {e}")),
    }
    if let Err(e) = extract(z, entry, diff_tmp) {
        return failed(e);
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(TEMP_SUFFIX);
    let tmp = PathBuf::from(tmp);
    if let Err(e) = bspatch::patch_file(&file, diff_tmp, &tmp) {
        return failed(format!("{e} — файл не изменён"));
    }
    if let Err(e) = durable_rename(&tmp, &file) {
        let _ = std::fs::remove_file(&tmp);
        return failed(format!("новый файл не встал на место ({e}) — файл не изменён"));
    }
    PatchJ::of(p, Applied, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_found_without_regard_to_case() {
        let root = std::env::temp_dir().join(format!("dxmod-patch-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(r"Meshes\Lux")).unwrap();
        std::fs::write(root.join(r"Meshes\Lux\Bridge01.NIF"), b"x").unwrap();
        let found = find_ci(&root, "meshes/LUX/bridge01.nif").unwrap();
        assert!(found.ends_with(r"Meshes\Lux\Bridge01.NIF"), "{}", found.display());
        assert!(find_ci(&root, "meshes/lux/none.nif").is_none());
        assert!(find_ci(&root, "meshes/lux").is_none(), "a folder is no file");
        let _ = std::fs::remove_dir_all(&root);
    }
}
