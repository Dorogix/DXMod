//! Known folders used by MO2's mappings (`FOLDERID_Documents`, `FOLDERID_LocalAppData`).

use std::path::PathBuf;

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows_sys::core::GUID;

use crate::wide::from_wide_ptr;

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut out: *mut u16 = std::ptr::null_mut();
    // SAFETY: valid GUID pointer; the returned buffer is freed with CoTaskMemFree.
    let hr =
        unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT as u32, std::ptr::null_mut(), &mut out) };
    // SAFETY: `out` is a NUL-terminated string when the call succeeded.
    let path = (hr >= 0).then(|| PathBuf::from(unsafe { from_wide_ptr(out) }));
    // SAFETY: freeing the shell allocation (null is allowed).
    unsafe { CoTaskMemFree(out.cast()) };
    path
}

/// The user's Documents folder (may be redirected, e.g. to OneDrive).
pub fn documents_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Documents)
}

/// `%LOCALAPPDATA%`.
pub fn local_app_data_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_LocalAppData)
}

/// `<Documents>\My Games\<game_folder_name>` as MO2 builds it (`gamegamebryo.cpp:386-418`,
/// first choice). `game_folder_name` is `Skyrim Special Edition` for the Steam edition.
pub fn my_games_dir(game_folder_name: &str) -> Option<PathBuf> {
    Some(documents_dir()?.join("My Games").join(game_folder_name))
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_folders_resolve() {
        assert!(super::documents_dir().is_some_and(|p| p.is_absolute()));
        assert!(super::local_app_data_dir().is_some_and(|p| p.is_dir()));
    }
}
