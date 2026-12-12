//! Folder copies of «Копия мода» and «Вернуть из копии»: real copies of every file (never hard
//! links: a copy shares nothing with the mod), built in a hidden staging folder on the mods
//! folder's own volume (`<mods>\.dxmod-copy\<run>`, skipped by DXMod, MO2 and «Склад» like every
//! `.dxmod-*` folder) and renamed into place only when complete — a power cut or an error never
//! leaves half a copy among the mods. A run removes its folder when it ends (done, failed or
//! refused), and the `.dxmod-copy` root with it when empty ([`finish_run`]); what a power cut
//! leaves behind is removed by the next run.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The staging folder inside the mods folder.
pub const STAGING: &str = ".dxmod-copy";

static RUN: AtomicU64 = AtomicU64::new(0);

/// Total size of the files under `dir`.
pub fn tree_size(dir: &Path) -> io::Result<u64> {
    let mut total = 0u64;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d)? {
            let e = e?;
            let meta = fs::metadata(e.path())?;
            if meta.is_dir() {
                todo.push(e.path());
            } else {
                total += meta.len();
            }
        }
    }
    Ok(total)
}

/// A fresh, empty run folder under `<mods>\.dxmod-copy` (hidden); leftovers of earlier runs are
/// removed first.
pub fn staging_run(mods_dir: &Path) -> io::Result<PathBuf> {
    let root = mods_dir.join(STAGING);
    if root.is_dir() {
        for e in fs::read_dir(&root)?.flatten() {
            let _ = remove_tree(&e.path());
        }
    }
    fs::create_dir_all(&root)?;
    crate::uninstall::set_hidden(&root);
    let run = root.join(format!(
        "{}-{}",
        std::process::id(),
        RUN.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = remove_tree(&run);
    fs::create_dir(&run)?;
    Ok(run)
}

/// The end of a run (done, failed or refused): its folder goes, then the `.dxmod-copy` root when
/// nothing else is in it (`remove_dir`: never a recursive delete of the root, another run's
/// folder stays). Nothing of the staging is left in the mods folder.
pub fn finish_run(run: &Path) {
    let _ = remove_tree(run);
    if let Some(root) = run.parent().filter(|r| r.file_name().is_some_and(|n| n == STAGING)) {
        let _ = fs::remove_dir(root);
    }
}

/// Copies the folder `from` to the new folder `to` (its parent must exist, `to` must not),
/// telling `progress` the bytes copied so far. Plain copies: a file DXMod made read-only because
/// «Склад» linked it (more than one name) gets its own data and loses that read-only mark.
/// `fail_after` (tests): an error once that many bytes are copied.
pub fn copy_tree(from: &Path, to: &Path, progress: &mut dyn FnMut(u64), fail_after: Option<u64>) -> io::Result<()> {
    let mut done = 0u64;
    copy_dir(from, to, &mut done, progress, fail_after)
}

fn copy_dir(
    from: &Path,
    to: &Path,
    done: &mut u64,
    progress: &mut dyn FnMut(u64),
    fail_after: Option<u64>,
) -> io::Result<()> {
    fs::create_dir(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let src = e.path();
        let dst = to.join(e.file_name());
        if fs::metadata(&src)?.is_dir() {
            copy_dir(&src, &dst, done, progress, fail_after)?;
            continue;
        }
        let n = fs::copy(&src, &dst)?;
        let ro = fs::metadata(&dst).map(|m| m.permissions().readonly()).unwrap_or(false);
        if ro && doryx_dedup::fsops::stat(&src).is_ok_and(|s| s.nlink > 1) {
            let mut p = fs::metadata(&dst)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            fs::set_permissions(&dst, p)?;
        }
        *done += n;
        progress(*done);
        if fail_after.is_some_and(|f| *done >= f) {
            return Err(io::Error::other("тестовый сбой копирования"));
        }
    }
    Ok(())
}

/// Removes a folder this module made, read-only files included.
pub fn remove_tree(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d)?.flatten() {
            let p = e.path();
            let Ok(meta) = fs::symlink_metadata(&p) else { continue };
            if meta.is_dir() {
                todo.push(p);
            } else if meta.permissions().readonly() {
                let mut perm = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perm.set_readonly(false);
                let _ = fs::set_permissions(&p, perm);
            }
        }
    }
    fs::remove_dir_all(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_whole_and_a_failed_one_leaves_nothing_in_place() {
        let d = std::env::temp_dir().join(format!("dxmod-copy-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let src = d.join("Мод");
        fs::create_dir_all(src.join(r"textures\a")).unwrap();
        fs::write(src.join("meta.ini"), "[General]\r\n").unwrap();
        fs::write(src.join(r"textures\a\b.dds"), vec![7u8; 5000]).unwrap();
        fs::create_dir_all(src.join("empty")).unwrap();
        assert_eq!(tree_size(&src).unwrap(), 5000 + 11);
        let run = staging_run(&d).unwrap();
        let mut seen = Vec::new();
        copy_tree(&src, &run.join("Мод"), &mut |n| seen.push(n), None).unwrap();
        assert_eq!(fs::read(run.join(r"Мод\textures\a\b.dds")).unwrap(), vec![7u8; 5000]);
        assert!(run.join(r"Мод\empty").is_dir());
        assert_eq!(seen.last().copied(), Some(5011));
        // A failure: the run folder is removed by the caller, nothing else exists.
        let run2 = staging_run(&d).unwrap();
        assert!(!run.exists(), "leftovers of an earlier run are removed");
        let e = copy_tree(&src, &run2.join("Мод"), &mut |_| {}, Some(1)).unwrap_err();
        assert!(e.to_string().contains("тестовый"));
        remove_tree(&run2).unwrap();
        assert!(!run2.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_finished_run_leaves_no_staging_root_unless_another_run_is_in_it() {
        let d = std::env::temp_dir().join(format!("dxmod-copy-finish-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let a = staging_run(&d).unwrap();
        fs::write(a.join("x.txt"), "x").unwrap();
        finish_run(&a);
        assert!(!d.join(STAGING).exists(), "an empty root goes too");
        // Another run still in it: the root stays (never removed recursively).
        let b = staging_run(&d).unwrap();
        let other = d.join(STAGING).join("other");
        fs::create_dir_all(&other).unwrap();
        finish_run(&b);
        assert!(!b.exists() && other.is_dir());
        // A folder that is not a run of `.dxmod-copy`: only itself goes.
        let plain = d.join("plain").join("run");
        fs::create_dir_all(&plain).unwrap();
        finish_run(&plain);
        assert!(!plain.exists() && d.join("plain").is_dir());
        let _ = fs::remove_dir_all(&d);
    }
}
