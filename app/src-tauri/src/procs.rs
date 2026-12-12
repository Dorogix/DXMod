//! Running programs as DXMod's refusals see them: the game, its loader, the tools that write
//! into a build (texconv, Pandora, xEdit…).
//!
//! The app sees every process of the PC, by exe name (a game started outside DXMod still blocks
//! writes). Tests see only the processes whose exe lies inside their own folders (the core's
//! scratch folder and the instances it opened): a game, MO2 or Pandora open on the developer's
//! PC, or a fake texconv of a parallel test, must not refuse a test's writes. Tests of the
//! refusals still start their fake programs inside their own scratch folder, so they are seen
//! exactly as the app sees real ones.
//!
//! Unit tests are always scoped. Integration tests (`tests/ipc.rs`) link the ordinary library
//! and ask for it with [`OWN_PROCESSES_ENV`]; like the Nexus test variables it is honoured only
//! where `doryx_nexus::client::env_overrides_allowed` (debug builds, the `qa` feature): a
//! release build ignores it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// `1`: this process's cores see only their own programs (tests; ignored by a release build).
pub const OWN_PROCESSES_ENV: &str = "DXMOD_TEST_OWN_PROCESSES";

/// The process list of one core.
#[derive(Debug, Default)]
pub struct Procs {
    /// Tests: the folders whose programs this core sees. `None`: every program (the app).
    roots: Option<Mutex<Vec<PathBuf>>>,
}

impl Procs {
    /// The list of a core whose data folder is `data_dir` (tests: its parent is the test's
    /// scratch folder).
    pub(crate) fn new(data_dir: &Path) -> Procs {
        let own_only = cfg!(test)
            || (doryx_nexus::client::env_overrides_allowed()
                && std::env::var(OWN_PROCESSES_ENV).is_ok_and(|v| v.trim() == "1"));
        let procs = Procs { roots: own_only.then(Mutex::default) };
        if let Some(base) = data_dir.parent() {
            procs.watch(base);
        }
        procs
    }

    /// Tests: programs inside `root` are seen too (the core's scratch folder, an opened instance
    /// and its game). The app sees every program anyway.
    pub(crate) fn watch(&self, root: &Path) {
        if let Some(roots) = &self.roots {
            let mut roots = crate::state::lock(roots);
            if !root.as_os_str().is_empty() && !roots.iter().any(|r| r == root) {
                roots.push(root.to_path_buf());
            }
        }
    }

    /// Tests: the folders whose programs this core sees; `None`: every program.
    fn scope(&self) -> Option<Vec<PathBuf>> {
        self.roots.as_ref().map(|r| crate::state::lock(r).clone())
    }

    /// Running processes (pid, exe name).
    fn list(&self) -> Vec<(u32, String)> {
        let all = doryx_vfs::running_processes().into_iter().map(|p| (p.pid, p.name));
        match self.scope() {
            None => all.collect(),
            Some(roots) => all
                .filter(|(pid, _)| visible(doryx_core::platform::process_image(*pid).as_deref(), &roots))
                .collect(),
        }
    }

    /// Pids of the running processes named `name` (case-insensitive), like
    /// `doryx_vfs::pids_by_name`.
    pub(crate) fn pids_by_name(&self, name: &str) -> Vec<u32> {
        self.list()
            .into_iter()
            .filter(|(_, n)| n.eq_ignore_ascii_case(name))
            .map(|(pid, _)| pid)
            .collect()
    }

    /// Lower-case exe names of the running processes.
    pub(crate) fn names(&self) -> HashSet<String> {
        self.list().into_iter().map(|(_, n)| n.to_lowercase()).collect()
    }

    /// The running processes named `name` with their image paths, like
    /// `doryx_core::platform::find_processes`.
    pub(crate) fn find(&self, name: &str) -> doryx_core::Result<Vec<doryx_core::platform::ProcessInfo>> {
        let found = doryx_core::platform::find_processes(name)?;
        Ok(match self.scope() {
            None => found,
            Some(roots) => found.into_iter().filter(|p| visible(p.image.as_deref(), &roots)).collect(),
        })
    }
}

/// Tests: a process is seen when its exe lies inside one of `roots` (an unreadable image is not
/// one of the test's programs).
fn visible(image: Option<&Path>, roots: &[PathBuf]) -> bool {
    image.is_some_and(|img| roots.iter().any(|r| crate::launch::strip_prefix_ci(img, r).is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_programs_inside_the_roots_are_seen() {
        let roots = [PathBuf::from(r"D:\x\dxmod-tests\a-1"), PathBuf::from(r"E:\Inst Тест")];
        assert!(visible(Some(Path::new(r"d:\X\DXMOD-TESTS\a-1\other\SkyrimSE.exe")), &roots));
        assert!(visible(Some(Path::new(r"E:\inst тест\Stock Game\skse64_loader.exe")), &roots));
        // The owner's game, another test's folder, a sibling with the same prefix, the root
        // itself and an unreadable image are not.
        assert!(!visible(Some(Path::new(r"D:\TrueAE\TRUEAE_V54_EXT\Stock Game\SkyrimSE.exe")), &roots));
        assert!(!visible(Some(Path::new(r"D:\x\dxmod-tests\b-1\texconv.exe")), &roots));
        assert!(!visible(Some(Path::new(r"D:\x\dxmod-tests\a-10\texconv.exe")), &roots));
        assert!(!visible(Some(Path::new(r"D:\x\dxmod-tests\a-1")), &roots));
        assert!(!visible(None, &roots));
        assert!(!visible(Some(Path::new(r"D:\x\dxmod-tests\a-1\SkyrimSE.exe")), &[]));
    }

    /// Unit tests are always scoped; a core sees programs of its own folders, not others'.
    #[test]
    fn a_test_core_sees_only_its_own_programs() {
        let p = Procs::new(Path::new(r"D:\x\dxmod-tests\a-1\dxmod-data"));
        assert_eq!(p.scope(), Some(vec![PathBuf::from(r"D:\x\dxmod-tests\a-1")]));
        p.watch(Path::new(r"E:\inst"));
        p.watch(Path::new(r"E:\inst"));
        p.watch(Path::new(""));
        assert_eq!(p.scope().unwrap().len(), 2);
        // The test runner itself lies outside: not seen.
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_string_lossy().into_owned();
        assert!(p.pids_by_name(&name).is_empty());
        assert!(!p.names().contains(&name.to_lowercase()));
        // Scoped to its own folder, it is.
        let mine = Procs::new(&me.parent().unwrap().join("x"));
        assert!(mine.pids_by_name(&name).contains(&std::process::id()));
        assert!(mine.find(&name).unwrap().iter().any(|p| p.pid == std::process::id()));
    }
}
