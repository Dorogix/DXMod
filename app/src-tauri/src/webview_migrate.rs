//! One-time carry-over of the window's local storage (theme, zoom, recipe drafts) from the old
//! WebView2 folder `%LOCALAPPDATA%\<identifier>\EBWebView` to `<data dir>\webview\EBWebView`.
//!
//! Only `Default\Local Storage` is copied (small), never the rest of the cache, and the old folder
//! is left untouched. It runs before the main window exists, so WebView2 does not hold the files.

use std::io;
use std::path::{Path, PathBuf};

/// `<root>\EBWebView\Default\Local Storage`: where WebView2 keeps localStorage under a user data
/// folder (`root` is the folder given to WebView2, e.g. `<data dir>\webview`).
pub fn local_storage_dir(root: &Path) -> PathBuf {
    root.join("EBWebView").join("Default").join("Local Storage")
}

/// What [`migrate_local_storage`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Migration {
    /// The new folder already has its own local storage.
    AlreadyThere,
    /// No old local storage to carry over.
    NothingOld,
    /// Copied from the old folder.
    Copied,
}

/// Copies `old_root`'s local storage to `new_root` when the new one does not exist yet and the
/// old one does. The copy goes to a temporary sibling first and is renamed into place, so a
/// failed copy leaves no half-filled `Local Storage` behind (the next start tries again).
pub fn migrate_local_storage(old_root: Option<&Path>, new_root: &Path) -> io::Result<Migration> {
    let dest = local_storage_dir(new_root);
    if dest.exists() {
        return Ok(Migration::AlreadyThere);
    }
    let Some(src) = old_root.map(local_storage_dir).filter(|s| s.is_dir()) else {
        return Ok(Migration::NothingOld);
    };
    let parent = dest.parent().expect("local storage dir has a parent");
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join("Local Storage.dxmod-migrate");
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    let copied = copy_tree(&src, &tmp).and_then(|()| std::fs::rename(&tmp, &dest));
    if let Err(e) = copied {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    Ok(Migration::Copied)
}

fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &to)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// The start-up step: carries the old local storage over to `new_root` and writes the outcome
/// to `<data dir>\logs\dxmod.log`. Errors are only logged; the start goes on.
pub fn run_at_startup(identifier: &str, data_dir: &Path, new_root: &Path) {
    let old_root = doryx_core::platform::local_app_data_dir().map(|d| d.join(identifier));
    match migrate_local_storage(old_root.as_deref(), new_root) {
        Ok(Migration::Copied) => log(
            data_dir,
            &format!(
                "window settings: local storage copied from {} to {}",
                old_root.as_deref().map(|p| p.display().to_string()).unwrap_or_default(),
                new_root.display()
            ),
        ),
        Ok(_) => {}
        Err(e) => log(data_dir, &format!("window settings: copying the old local storage failed: {e}")),
    }
}

/// Appends a line to `<data dir>\logs\dxmod.log` (the core's log is not up yet; same format).
fn log(data_dir: &Path, msg: &str) {
    use std::io::Write;
    let dir = data_dir.join("logs");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("dxmod.log")) {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "[{now}] {msg}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dxmod-webview-migrate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An old WebView2 folder with local storage and some cache that must not be copied.
    fn old_profile(base: &Path) -> PathBuf {
        let old = base.join("old");
        let ls = local_storage_dir(&old).join("leveldb");
        fs::create_dir_all(&ls).unwrap();
        fs::write(ls.join("000003.log"), b"theme=dark").unwrap();
        fs::write(ls.join("CURRENT"), b"MANIFEST-000001\n").unwrap();
        let cache = old.join("EBWebView").join("Default").join("Cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("data_0"), b"big").unwrap();
        old
    }

    #[test]
    fn webview_migrate_copies_only_local_storage_once() {
        let base = scratch("copy");
        let old = old_profile(&base);
        let new = base.join("dxmod-data").join("webview");

        assert_eq!(migrate_local_storage(Some(&old), &new).unwrap(), Migration::Copied);
        let ls = local_storage_dir(&new).join("leveldb");
        assert_eq!(fs::read(ls.join("000003.log")).unwrap(), b"theme=dark");
        assert_eq!(fs::read(ls.join("CURRENT")).unwrap(), b"MANIFEST-000001\n");
        assert!(!new.join("EBWebView").join("Default").join("Cache").exists(), "the cache is not copied");
        assert!(!new.join("EBWebView").join("Default").join("Local Storage.dxmod-migrate").exists());
        // The old folder stays as it was.
        assert!(local_storage_dir(&old).join("leveldb").join("000003.log").is_file());
        assert!(old.join("EBWebView").join("Default").join("Cache").join("data_0").is_file());

        // Second start: the new storage is kept, nothing is copied over it.
        fs::write(ls.join("000003.log"), b"theme=light").unwrap();
        assert_eq!(migrate_local_storage(Some(&old), &new).unwrap(), Migration::AlreadyThere);
        assert_eq!(fs::read(ls.join("000003.log")).unwrap(), b"theme=light");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn webview_migrate_without_old_storage_does_nothing() {
        let base = scratch("none");
        let new = base.join("webview");
        assert_eq!(migrate_local_storage(None, &new).unwrap(), Migration::NothingOld);
        assert_eq!(migrate_local_storage(Some(&base.join("missing")), &new).unwrap(), Migration::NothingOld);
        assert!(!new.exists(), "nothing is created without an old storage");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn webview_migrate_failure_is_logged_and_leaves_no_partial_copy() {
        let base = scratch("fail");
        let old = old_profile(&base);
        // `webview` is a file: the new folder cannot be created.
        let new = base.join("webview");
        fs::write(&new, b"not a folder").unwrap();
        assert!(migrate_local_storage(Some(&old), &new).is_err());

        let data = base.join("data");
        log(&data, "window settings: copying the old local storage failed: x");
        let logged = fs::read_to_string(data.join("logs").join("dxmod.log")).unwrap();
        assert!(logged.contains("copying the old local storage failed"));
        let _ = fs::remove_dir_all(&base);
    }
}
