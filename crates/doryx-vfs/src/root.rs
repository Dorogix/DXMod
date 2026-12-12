//! Root deploy: Root Builder "link" mode parity (research-mo2.md section 3).
//!
//! `<mod>\Root\<rel>` is hard-linked to `<game>\<rel>` before launch and removed afterwards.
//! Enabled mods' Root folders are taken in ascending priority with `overwrite\Root` last; a later
//! folder wins. Game files that would be replaced are moved into a backup first. All bookkeeping
//! lives in a DXMod-private state file (never Root Builder's `plugins\data` files), written
//! before anything in the game folder changes, so [`RootDeployer::recover`] can undo a crash.
//!
//! On [`RootDeployer::clear`] (Root Builder `clear()` = `sync()` + remove + restore):
//! - a deployed file the game replaced is copied back to its source in the mod,
//! - a new game-root file is moved to `overwrite\Root\<rel>`,
//! - a changed original game file is copied to `overwrite\Root\<rel>` (and left in place),
//! - links are removed, backups are moved back, folders that did not exist before are removed
//!   when empty.
//!
//! **Isolated** deploys ([`RootConfig::sync_root`], DXMod's crash hunter test runs): every file is
//! copied instead of hard-linked (TrueAE: 1 254 files, 342 MB, about 1.5 s), so the game cannot
//! change a mod's file in place; the game's own configuration files (`.ini`, `.json`, ...) are
//! backed up before the run; on clear every change goes to `sync_root` — never to the mods or
//! `overwrite\Root` — and a changed or deleted original configuration file is put back. A changed
//! original file of another kind (an exe or DLL of the game) is kept in `sync_root` and reported in
//! the warnings: it cannot be put back.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::exclusions::Exclusions;
use crate::fsutil::{self, Entry};
use crate::wide::{is_within, normalize_path, strip_prefix_ci};

/// Root Builder's built-in default exclusions.
pub const ROOT_BUILDER_DEFAULT_EXCLUSIONS: &str = "Saves,Morrowind.ini,Data,Data Files";
/// `RootBuilder\exclusions` of the TrueAE instance (`ModOrganizer.ini [Plugins]`).
pub const TRUEAE_EXCLUSIONS: &str =
    "Saves,Morrowind.ini,Data,Data Files,Data,Data Files,PrecacheGrass.txt";

/// Splits a `RootBuilder\exclusions` value (comma-separated, like the plugin does).
pub fn parse_exclusions(setting: &str) -> Vec<String> {
    setting
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

const STATE_FORMAT: u32 = 1;

/// Inputs of a Root deployment.
#[derive(Clone, Debug)]
pub struct RootConfig {
    /// The game folder (`gamePath`, e.g. `<instance>\Stock Game`).
    pub game_dir: PathBuf,
    /// Enabled mods' `Root` folders in ascending priority (missing ones are skipped).
    pub mod_roots: Vec<PathBuf>,
    /// `<overwrite>\Root`: deployed last and receives new or changed game-root files on clear.
    pub overwrite_root: PathBuf,
    /// Exclusion entries (see [`parse_exclusions`]).
    pub exclusions: Vec<String>,
    /// DXMod-private folder for the state file and backups.
    pub state_dir: PathBuf,
    /// MO2 base folder (holds `plugins\data\RootBuilder`); deploy refuses while MO2 has a build.
    pub mo2_dir: Option<PathBuf>,
    /// Compare contents (FNV-1a) in addition to size and time when detecting changed files.
    pub hash: bool,
    /// Isolated deploy (see the module docs): `Some(folder)` receives every change on clear.
    pub sync_root: Option<PathBuf>,
}

/// Largest original game configuration file an isolated deploy backs up.
const MAX_ORIGINAL: u64 = 8 << 20;

/// Configuration files: an isolated deploy backs up the game's own ones.
const CONFIG_EXTS: [&str; 9] = ["ini", "json", "toml", "yaml", "yml", "txt", "xml", "cfg", "log"];

fn is_config_file(rel: &Path) -> bool {
    rel.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| CONFIG_EXTS.contains(&e.as_str()))
}

/// One file of the deploy set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootFile {
    /// Path relative to the game folder (spelling of the winning source).
    pub rel: PathBuf,
    /// Absolute source file in a mod's Root folder.
    pub source: PathBuf,
}

/// Deploy set and which game files it would replace.
#[derive(Clone, Debug, Default)]
pub struct RootPlan {
    pub files: Vec<RootFile>,
    /// Relative paths of existing game files that would be backed up and replaced.
    pub replaces: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

/// How a file was put into the game folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeployMethod {
    Hardlink,
    /// Fallback when hard links are impossible (different volume); like Root Builder copy mode.
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Deploying,
    Deployed,
    /// `clear` synced the changes and is removing the deployment: a retry after a failure (a
    /// locked file) must not sync again — a game original already moved back would look like a
    /// changed deployed file.
    Clearing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DeployedFile {
    rel: PathBuf,
    source: PathBuf,
    /// The game had a file there; it was (or is being) moved into the backup.
    replaced: bool,
    method: Option<DeployMethod>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SnapFile {
    rel: PathBuf,
    size: u64,
    mtime: u64,
    hash: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct State {
    format: u32,
    tool: String,
    phase: Phase,
    pid: u32,
    created_unix: u64,
    game_dir: PathBuf,
    overwrite_root: PathBuf,
    exclusions: Vec<String>,
    hash: bool,
    /// Isolated deploy: where changes go on clear.
    #[serde(default)]
    sync_root: Option<PathBuf>,
    /// Isolated deploy: original game configuration files backed up before the run (relative).
    #[serde(default)]
    originals: Vec<PathBuf>,
    files: Vec<DeployedFile>,
    /// Valid game-root files before deploy, keyed by lower-case relative path.
    snapshot: BTreeMap<String, SnapFile>,
    /// Valid game-root folders before deploy (lower-case relative paths).
    snapshot_dirs: BTreeSet<String>,
}

/// Outcome of [`RootDeployer::deploy`].
#[derive(Clone, Debug, Default)]
pub struct DeployReport {
    pub linked: usize,
    pub copied: usize,
    pub backed_up: usize,
    pub warnings: Vec<String>,
    pub elapsed: Duration,
}

/// Outcome of [`RootDeployer::clear`] / [`RootDeployer::recover`].
#[derive(Clone, Debug, Default)]
pub struct ClearReport {
    /// Deployed files removed from the game folder.
    pub removed: usize,
    /// Original game files moved back from the backup.
    pub restored: usize,
    /// Mod sources updated because the game replaced a deployed file.
    pub synced_to_source: Vec<PathBuf>,
    /// Files written to `overwrite\Root` (new or changed game-root files).
    pub synced_to_overwrite: Vec<PathBuf>,
    /// Isolated deploy: original game files put back after the run changed or deleted them.
    pub restored_originals: Vec<PathBuf>,
    /// Isolated deploy: original game files (not configuration files) the run changed: kept in
    /// `sync_root`, left changed in the game folder.
    pub changed_game_files: Vec<PathBuf>,
    pub removed_dirs: usize,
    /// True when an interrupted deploy (crash before launch) was rolled back.
    pub rolled_back_partial_deploy: bool,
    pub warnings: Vec<String>,
}

/// Deploys and clears Root files for one game folder.
#[derive(Clone, Debug)]
pub struct RootDeployer {
    cfg: RootConfig,
}

impl RootDeployer {
    pub fn new(cfg: RootConfig) -> Self {
        Self { cfg }
    }

    pub fn config(&self) -> &RootConfig {
        &self.cfg
    }

    fn key(&self) -> String {
        path_safe(&self.cfg.game_dir.to_string_lossy()).to_lowercase()
    }

    /// `<state_dir>\root-<game key>.json`.
    pub fn state_path(&self) -> PathBuf {
        self.cfg.state_dir.join(format!("root-{}.json", self.key()))
    }

    /// `<state_dir>\root-<game key>.originals\`: an isolated deploy's original config files.
    pub fn originals_dir(&self) -> PathBuf {
        self.cfg
            .state_dir
            .join(format!("root-{}.originals", self.key()))
    }

    /// `<state_dir>\root-<game key>.backup\`.
    pub fn backup_dir(&self) -> PathBuf {
        self.cfg
            .state_dir
            .join(format!("root-{}.backup", self.key()))
    }

    /// True when a deployment is active or was interrupted.
    pub fn is_deployed(&self) -> bool {
        self.state_path().is_file()
    }

    /// Process id of the process that wrote the current deployment state (`None` without a
    /// readable state). Lets a second manager process tell a live deployment from a crashed one.
    pub fn owner_pid(&self) -> Option<u32> {
        read_state(&self.state_path()).ok().map(|s| s.pid)
    }

    /// MO2 Root Builder `BuildData.json` for this game folder, if MO2 has an active build.
    pub fn mo2_build_active(&self) -> Option<PathBuf> {
        mo2_root_build(self.cfg.mo2_dir.as_deref()?, &self.cfg.game_dir)
    }

    /// Computes the deploy set without touching anything.
    pub fn plan(&self) -> Result<RootPlan> {
        let game = normalize_path(&self.cfg.game_dir)?;
        let ex = Exclusions::new(&self.cfg.exclusions);
        let mut plan = RootPlan {
            warnings: ex.warnings.clone(),
            ..RootPlan::default()
        };
        let mut set: BTreeMap<String, RootFile> = BTreeMap::new();
        let mut roots: Vec<&PathBuf> = self.cfg.mod_roots.iter().collect();
        roots.push(&self.cfg.overwrite_root);
        for root in roots {
            for e in fsutil::walk(root, &ex).map_err(|e| Error::root_io(root, e))? {
                if e.is_dir {
                    continue;
                }
                let key = lower(&e.rel);
                set.insert(
                    key,
                    RootFile {
                        source: root.join(&e.rel),
                        rel: e.rel,
                    },
                );
            }
        }
        for f in set.into_values() {
            let target = game.join(&f.rel);
            if target.is_dir() {
                return Err(Error::RootTargetIsDirectory(target));
            }
            if target.is_file() {
                plan.replaces.push(f.rel.clone());
            }
            plan.files.push(f);
        }
        Ok(plan)
    }

    /// Backs up, links and records the deploy set. Refuses when a stale DXMod state or an
    /// active MO2 Root Builder build exists. On failure the partial deployment is rolled back.
    pub fn deploy(&self) -> Result<DeployReport> {
        let start = Instant::now();
        let state_path = self.state_path();
        if state_path.exists() {
            return Err(Error::StaleRootDeployment(state_path));
        }
        if let Some(p) = self.mo2_build_active() {
            return Err(Error::Mo2RootBuildActive(p));
        }
        let game = normalize_path(&self.cfg.game_dir)?;
        let plan = self.plan()?;
        let mut report = DeployReport {
            warnings: plan.warnings.clone(),
            ..DeployReport::default()
        };
        let ex = Exclusions::new(&self.cfg.exclusions);
        let (snapshot, snapshot_dirs) = snapshot(&game, &ex, self.cfg.hash)?;
        let mut state = State {
            format: STATE_FORMAT,
            tool: "DXMod".into(),
            phase: Phase::Deploying,
            pid: std::process::id(),
            created_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            game_dir: game.clone(),
            overwrite_root: self.cfg.overwrite_root.clone(),
            exclusions: self.cfg.exclusions.clone(),
            hash: self.cfg.hash,
            sync_root: self.cfg.sync_root.clone(),
            originals: Vec::new(),
            files: plan
                .files
                .iter()
                .map(|f| DeployedFile {
                    rel: f.rel.clone(),
                    source: f.source.clone(),
                    replaced: game.join(&f.rel).is_file(),
                    method: None,
                })
                .collect(),
            snapshot,
            snapshot_dirs,
        };
        if state.sync_root.is_some() {
            // Isolated: the game's own configuration files, so a change can be put back.
            let dir = self.originals_dir();
            let _ = fs::remove_dir_all(&dir);
            let planned: BTreeSet<String> = state.files.iter().map(|f| lower(&f.rel)).collect();
            for s in state.snapshot.values() {
                if !is_config_file(&s.rel) || s.size > MAX_ORIGINAL || planned.contains(&lower(&s.rel)) {
                    continue;
                }
                let to = dir.join(&s.rel);
                fsutil::create_parents(&to).map_err(|e| Error::root_io(&to, e))?;
                fs::copy(game.join(&s.rel), &to).map_err(|e| Error::root_io(&to, e))?;
                // Flushed to disk (a read-only copy cannot be opened for that: best effort).
                let _ = fs::OpenOptions::new()
                    .write(true)
                    .open(&to)
                    .and_then(|f| f.sync_all());
                state.originals.push(s.rel.clone());
            }
        }
        write_state(&state_path, &state)?;
        match self.deploy_files(&game, &mut state, &mut report) {
            Ok(()) => {
                state.phase = Phase::Deployed;
                write_state(&state_path, &state)?;
                report.elapsed = start.elapsed();
                Ok(report)
            }
            Err(e) => {
                let _ = write_state(&state_path, &state);
                let _ = self.recover();
                Err(e)
            }
        }
    }

    fn deploy_files(
        &self,
        game: &Path,
        state: &mut State,
        report: &mut DeployReport,
    ) -> Result<()> {
        let backup = self.backup_dir();
        let game_volume = fsutil::volume_of(game);
        for f in state.files.iter().filter(|f| f.replaced) {
            let target = game.join(&f.rel);
            fsutil::move_file(&target, &backup.join(&f.rel))
                .map_err(|e| Error::root_io(&target, e))?;
            report.backed_up += 1;
        }
        let mut warned_volumes = BTreeSet::new();
        for i in 0..state.files.len() {
            let (rel, source) = (state.files[i].rel.clone(), state.files[i].source.clone());
            let target = game.join(&rel);
            fsutil::create_parents(&target).map_err(|e| Error::root_io(&target, e))?;
            let same_volume = game_volume.is_some() && fsutil::volume_of(&source) == game_volume;
            let isolated_copy = state.sync_root.is_some();
            let method = if isolated_copy {
                fs::copy(&source, &target).map_err(|e| Error::root_io(&target, e))?;
                DeployMethod::Copy
            } else if same_volume {
                match fs::hard_link(&source, &target) {
                    Ok(()) => DeployMethod::Hardlink,
                    Err(e) => {
                        report.warnings.push(format!(
                            "hard link failed for {} ({e}); copied instead",
                            target.display()
                        ));
                        fs::copy(&source, &target).map_err(|e| Error::root_io(&target, e))?;
                        DeployMethod::Copy
                    }
                }
            } else {
                let vol = fsutil::volume_of(&source).unwrap_or_default();
                if warned_volumes.insert(vol.clone()) {
                    report.warnings.push(format!(
                        "Root files on {vol} are not on the game volume; they are copied instead of hard-linked"
                    ));
                }
                fs::copy(&source, &target).map_err(|e| Error::root_io(&target, e))?;
                DeployMethod::Copy
            };
            match method {
                DeployMethod::Hardlink => report.linked += 1,
                DeployMethod::Copy => report.copied += 1,
            }
            state.files[i].method = Some(method);
        }
        Ok(())
    }

    /// Syncs changes back, removes the deployment and restores the backups. No-op without state.
    pub fn clear(&self) -> Result<ClearReport> {
        let path = self.state_path();
        if !path.exists() {
            return Ok(ClearReport::default());
        }
        let mut state = read_state(&path)?;
        let mut report = ClearReport::default();
        match state.phase {
            Phase::Deployed => {
                self.sync(&state, &mut report)?;
                // Durable before anything is removed or moved back (see `Phase::Clearing`).
                state.phase = Phase::Clearing;
                write_state(&path, &state)?;
            }
            Phase::Deploying => report.rolled_back_partial_deploy = true,
            Phase::Clearing => {}
        }
        self.undeploy(&state, &mut report)?;
        Ok(report)
    }

    /// Call on startup: clears a deployment left behind by a crash. `None` when there was none.
    pub fn recover(&self) -> Result<Option<ClearReport>> {
        if !self.state_path().exists() {
            return Ok(None);
        }
        self.clear().map(Some)
    }

    /// Root Builder `syncFiles`.
    fn sync(&self, state: &State, report: &mut ClearReport) -> Result<()> {
        let game = &state.game_dir;
        let ex = Exclusions::new(&state.exclusions);
        let deployed: BTreeMap<String, &DeployedFile> =
            state.files.iter().map(|f| (lower(&f.rel), f)).collect();
        let entries = fsutil::walk(game, &ex).map_err(|e| Error::root_io(game, e))?;
        for Entry { rel, is_dir } in entries {
            if is_dir {
                continue;
            }
            let key = lower(&rel);
            let path = game.join(&rel);
            if let Some(d) = deployed.get(&key) {
                let changed = match d.method {
                    Some(DeployMethod::Hardlink) => !fsutil::same_file(&path, &d.source),
                    Some(DeployMethod::Copy) => differs(&path, &d.source, state.hash),
                    None => false,
                };
                if changed {
                    match &state.sync_root {
                        // Isolated: the mod keeps its file; the change is kept aside.
                        Some(sr) => {
                            let dest = sr.join(&rel);
                            fsutil::copy_over(&path, &dest)
                                .map_err(|e| Error::root_io(&dest, e))?;
                            report.synced_to_overwrite.push(dest);
                        }
                        None => {
                            fsutil::copy_over(&path, &d.source)
                                .map_err(|e| Error::root_io(&d.source, e))?;
                            report.synced_to_source.push(d.source.clone());
                        }
                    }
                }
            } else if let Some(s) = state.snapshot.get(&key) {
                if snapshot_differs(&path, s, state.hash) {
                    let dest = state
                        .sync_root
                        .as_ref()
                        .unwrap_or(&state.overwrite_root)
                        .join(&rel);
                    fsutil::copy_over(&path, &dest).map_err(|e| Error::root_io(&dest, e))?;
                    report.synced_to_overwrite.push(dest.clone());
                    if state.sync_root.is_some() {
                        // Isolated: the game file goes back to what it was, when it can.
                        let orig = self.originals_dir().join(&s.rel);
                        if state.originals.iter().any(|o| lower(o) == key) && orig.is_file() {
                            fsutil::copy_over(&orig, &path).map_err(|e| Error::root_io(&path, e))?;
                            report.restored_originals.push(path.clone());
                        } else {
                            report.warnings.push(format!(
                                "game file {} changed during the run and cannot be put back (kept in {})",
                                path.display(),
                                dest.display()
                            ));
                            report.changed_game_files.push(path.clone());
                        }
                    }
                }
            } else {
                let dest = state
                    .sync_root
                    .as_ref()
                    .unwrap_or(&state.overwrite_root)
                    .join(&rel);
                if dest.exists() {
                    fsutil::remove_file_force(&dest).map_err(|e| Error::root_io(&dest, e))?;
                }
                fsutil::move_file(&path, &dest).map_err(|e| Error::root_io(&path, e))?;
                report.synced_to_overwrite.push(dest);
            }
        }
        if state.sync_root.is_some() {
            // Original config files the run deleted come back too.
            for rel in &state.originals {
                let path = game.join(rel);
                let orig = self.originals_dir().join(rel);
                if !path.exists() && orig.is_file() {
                    fsutil::copy_over(&orig, &path).map_err(|e| Error::root_io(&path, e))?;
                    report.restored_originals.push(path);
                }
            }
        }
        Ok(())
    }

    /// Removes deployed files, moves backups back, removes new empty folders, drops the state.
    fn undeploy(&self, state: &State, report: &mut ClearReport) -> Result<()> {
        let game = &state.game_dir;
        let backup = self.backup_dir();
        for f in &state.files {
            let target = game.join(&f.rel);
            let backup_file = backup.join(&f.rel);
            let ours = match state.phase {
                // A target that replaced a game file is ours only while that file's backup still
                // exists, or while it is still our hard link: once the backup was moved back (a
                // clear that failed half way), the file there IS the game's original.
                Phase::Deployed | Phase::Clearing => {
                    f.method.is_some()
                        && (!f.replaced
                            || backup_file.exists()
                            || (f.method == Some(DeployMethod::Hardlink)
                                && fsutil::same_file(&target, &f.source)))
                }
                // Nothing ran yet: anything at a target we planned is ours, unless the original
                // was never moved away (its backup does not exist).
                Phase::Deploying => !f.replaced || backup_file.exists(),
            };
            if ours && target.symlink_metadata().is_ok() {
                // Clearing read-only on a hard link also clears it on the mod file; put it back,
                // but only if the target still is that link (the game may have replaced it).
                let readonly_peer = (f.method == Some(DeployMethod::Hardlink)
                    && fsutil::same_file(&target, &f.source))
                .then_some(f.source.as_path());
                fsutil::remove_link(&target, readonly_peer)
                    .map_err(|e| Error::root_io(&target, e))?;
                report.removed += 1;
            }
            if f.replaced && backup_file.exists() {
                if target.exists() {
                    report.warnings.push(format!(
                        "{} exists; backup kept at {}",
                        target.display(),
                        backup_file.display()
                    ));
                } else {
                    fsutil::move_file(&backup_file, &target)
                        .map_err(|e| Error::root_io(&target, e))?;
                    report.restored += 1;
                }
            }
        }
        // Remove folders that did not exist before deploy, deepest first, when empty.
        let ex = Exclusions::new(&state.exclusions);
        let mut new_dirs: Vec<PathBuf> = fsutil::walk(game, &ex)
            .map_err(|e| Error::root_io(game, e))?
            .into_iter()
            .filter(|e| e.is_dir && !state.snapshot_dirs.contains(&lower(&e.rel)))
            .map(|e| e.rel)
            .collect();
        new_dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for d in new_dirs {
            let p = game.join(&d);
            if fs::read_dir(&p)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false)
                && fs::remove_dir(&p).is_ok()
            {
                report.removed_dirs += 1;
            }
        }
        // Drop the backup folder if everything was restored.
        if backup.exists() {
            let leftovers = fsutil::walk(&backup, &Exclusions::default())
                .map(|v| v.iter().any(|e| !e.is_dir))
                .unwrap_or(true);
            if leftovers {
                report
                    .warnings
                    .push(format!("backup folder kept: {}", backup.display()));
            } else {
                let _ = fs::remove_dir_all(&backup);
            }
        }
        let originals = self.originals_dir();
        if originals.exists() {
            let _ = fs::remove_dir_all(&originals);
        }
        fs::remove_file(self.state_path()).map_err(|e| Error::root_io(self.state_path(), e))?;
        Ok(())
    }
}

fn lower(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn snapshot(
    game: &Path,
    ex: &Exclusions,
    hash: bool,
) -> Result<(BTreeMap<String, SnapFile>, BTreeSet<String>)> {
    let mut files = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    for e in fsutil::walk(game, ex).map_err(|e| Error::root_io(game, e))? {
        if e.is_dir {
            dirs.insert(lower(&e.rel));
            continue;
        }
        let p = game.join(&e.rel);
        let (size, mtime) = fsutil::size_mtime(&p).map_err(|err| Error::root_io(&p, err))?;
        let h = if hash {
            Some(fsutil::hash_file(&p).map_err(|err| Error::root_io(&p, err))?)
        } else {
            None
        };
        files.insert(
            lower(&e.rel),
            SnapFile {
                rel: e.rel,
                size,
                mtime,
                hash: h,
            },
        );
    }
    Ok((files, dirs))
}

fn differs(a: &Path, b: &Path, hash: bool) -> bool {
    match (fsutil::size_mtime(a), fsutil::size_mtime(b)) {
        (Ok((sa, ta)), Ok((sb, tb))) => {
            if sa != sb {
                true
            } else if hash {
                fsutil::hash_file(a).ok() != fsutil::hash_file(b).ok()
            } else {
                ta != tb
            }
        }
        _ => true,
    }
}

/// Root Builder: with hashing only the hash decides, otherwise size and time.
fn snapshot_differs(p: &Path, s: &SnapFile, hash: bool) -> bool {
    match fsutil::size_mtime(p) {
        Ok((size, mtime)) => {
            if size != s.size {
                true
            } else if hash && s.hash.is_some() {
                fsutil::hash_file(p).ok() != s.hash
            } else {
                mtime != s.mtime
            }
        }
        Err(_) => true,
    }
}

fn write_state(path: &Path, state: &State) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::root_io(parent, e))?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(state).map_err(|e| Error::BadState {
        path: path.into(),
        error: e.to_string(),
    })?;
    // Durable: flushed before the rename, and the renamed file flushed again (its metadata).
    {
        use std::io::Write as _;
        let mut f = fs::File::create(&tmp).map_err(|e| Error::root_io(&tmp, e))?;
        f.write_all(&json).map_err(|e| Error::root_io(&tmp, e))?;
        f.sync_all().map_err(|e| Error::root_io(&tmp, e))?;
    }
    fs::rename(&tmp, path).map_err(|e| Error::root_io(path, e))?;
    if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
        let _ = f.sync_all();
    }
    Ok(())
}

fn read_state(path: &Path) -> Result<State> {
    let bytes = fs::read(path).map_err(|e| Error::root_io(path, e))?;
    let s: State = serde_json::from_slice(&bytes).map_err(|e| Error::BadState {
        path: path.into(),
        error: e.to_string(),
    })?;
    if s.format != STATE_FORMAT {
        return Err(Error::BadState {
            path: path.into(),
            error: format!("unknown format {}", s.format),
        });
    }
    Ok(s)
}

/// Root Builder `pathSafeString`: spaces and dots become `_`, `<>:|*\/?"` are removed.
pub fn path_safe(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            ' ' | '.' => Some('_'),
            '<' | '>' | ':' | '|' | '*' | '\\' | '/' | '?' | '"' => None,
            c => Some(c),
        })
        .collect()
}

/// `<mo2_dir>\plugins\data\RootBuilder\<pathSafe(gamePath)>\<version>\BuildData.json`, if any.
/// Its presence means MO2 deployed Root files and has not cleared them yet.
pub fn mo2_root_build(mo2_dir: &Path, game_dir: &Path) -> Option<PathBuf> {
    let base = mo2_dir.join("plugins").join("data").join("RootBuilder");
    let want = path_safe(game_dir.to_string_lossy().trim_end_matches(['\\', '/'])).to_lowercase();
    for e in fs::read_dir(&base).ok()?.flatten() {
        if !e.file_name().to_string_lossy().to_lowercase().eq(&want) || !e.path().is_dir() {
            continue;
        }
        for v in fs::read_dir(e.path()).ok()?.flatten() {
            let f = v.path().join("BuildData.json");
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// Root Builder `redirect`: an executable inside an enabled mod's Root folder is started from
/// the game folder instead (after deploy it exists there). `None` when no redirect applies.
pub fn redirect_binary(binary: &Path, mod_roots: &[PathBuf], game_dir: &Path) -> Option<PathBuf> {
    if is_within(binary, game_dir) {
        return None;
    }
    mod_roots.iter().find_map(|r| {
        strip_prefix_ci(binary, r)
            .filter(|rel| !rel.as_os_str().is_empty())
            .map(|rel| game_dir.join(rel))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx {
        base: PathBuf,
        game: PathBuf,
        root: PathBuf,
    }

    fn fixture(name: &str) -> Fx {
        let base = std::env::temp_dir().join(format!("doryx-root-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let game = base.join("game");
        let root = base.join(r"mods\M\Root");
        let w = |p: PathBuf, d: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, d).unwrap();
        };
        w(game.join("SkyrimSE.exe"), "game exe");
        w(game.join("game.dll"), "game original dll");
        w(game.join("GameOriginal.ini"), "[Original]");
        w(game.join("game2.dll"), "game original dll 2");
        w(root.join("game.dll"), "mod dll");
        w(root.join("zz_extra.dll"), "mod extra");
        Fx { base, game, root }
    }

    fn deployer(fx: &Fx, sync_root: Option<PathBuf>) -> RootDeployer {
        RootDeployer::new(RootConfig {
            game_dir: fx.game.clone(),
            mod_roots: vec![fx.root.clone()],
            overwrite_root: fx.base.join(r"overwrite\Root"),
            exclusions: parse_exclusions(ROOT_BUILDER_DEFAULT_EXCLUSIONS),
            state_dir: fx.base.join("state"),
            mo2_dir: None,
            hash: true,
            sync_root,
        })
    }

    fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        fsutil::walk(dir, &Exclusions::default())
            .unwrap()
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| (lower(&e.rel), fs::read(dir.join(&e.rel)).unwrap()))
            .collect()
    }

    /// A clear that fails half way (a locked file) and is retried by `recover`: the game original
    /// already moved back is neither synced onto the mod nor deleted.
    #[test]
    fn a_clear_that_fails_half_way_is_retried_without_damage() {
        use std::os::windows::fs::OpenOptionsExt;
        let fx = fixture("half");
        let game_before = files(&fx.game);
        let mod_before = files(&fx.root);
        let d = deployer(&fx, None);
        d.deploy().unwrap();
        assert_eq!(fs::read_to_string(fx.game.join("game.dll")).unwrap(), "mod dll");
        // Another program holds the last deployed file (no delete sharing): the clear moves the
        // game's game.dll back, then fails on zz_extra.dll.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ
            .open(fx.game.join("zz_extra.dll"))
            .unwrap();
        assert!(d.clear().is_err(), "the locked file stops the clear");
        assert_eq!(
            fs::read_to_string(fx.game.join("game.dll")).unwrap(),
            "game original dll",
            "moved back before the failure"
        );
        let state = read_state(&d.state_path()).unwrap();
        assert_eq!(state.phase, Phase::Clearing, "durable before the removal");
        drop(held);
        let r = d.recover().unwrap().unwrap();
        assert!(r.synced_to_source.is_empty(), "no second sync: {r:?}");
        assert_eq!(files(&fx.game), game_before, "the game folder is as before");
        assert_eq!(files(&fx.root), mod_before, "the mod is unchanged");
        assert!(!d.state_path().exists());
        let _ = fs::remove_dir_all(&fx.base);
    }

    /// Isolated deploy: every file copied; the game's own config file changed by the run is put
    /// back, a changed game DLL is kept aside and reported, new files go to the sync folder, the
    /// mod is never written.
    #[test]
    fn an_isolated_clear_puts_the_game_config_back() {
        let fx = fixture("iso");
        let game_before = files(&fx.game);
        let mod_before = files(&fx.root);
        let sync = fx.base.join("sync");
        let d = deployer(&fx, Some(sync.clone()));
        let rep = d.deploy().unwrap();
        assert_eq!((rep.linked, rep.copied), (0, 2), "everything copied");
        // The run: a deployed file and two game files changed, a new file, a game config deleted.
        fs::write(fx.game.join("zz_extra.dll"), "changed by the game").unwrap();
        fs::write(fx.game.join("GameOriginal.ini"), "[Changed]").unwrap();
        fs::write(fx.game.join("game2.dll"), "patched by the game").unwrap();
        fs::write(fx.game.join("new.log"), "log").unwrap();
        let r = d.clear().unwrap();
        assert_eq!(files(&fx.root), mod_before, "the mod is never written");
        assert_eq!(
            fs::read_to_string(fx.game.join("GameOriginal.ini")).unwrap(),
            "[Original]",
            "the game config is put back"
        );
        assert_eq!(r.restored_originals.len(), 1, "{r:?}");
        assert!(
            r.warnings.iter().any(|w| w.contains("game2.dll")),
            "a changed game DLL is reported: {:?}",
            r.warnings
        );
        assert_eq!(r.changed_game_files, [fx.game.join("game2.dll")]);
        let kept = files(&sync);
        assert_eq!(kept["zz_extra.dll"], b"changed by the game");
        assert_eq!(kept["gameoriginal.ini"], b"[Changed]");
        assert_eq!(kept["game2.dll"], b"patched by the game");
        assert_eq!(kept["new.log"], b"log");
        let mut expect = game_before.clone();
        expect.insert("game2.dll".into(), b"patched by the game".to_vec());
        assert_eq!(files(&fx.game), expect, "only the game DLL stays changed");
        let _ = fs::remove_dir_all(&fx.base);
    }

    #[test]
    fn path_safe_matches_root_builder() {
        assert_eq!(
            path_safe("D:/TrueAE/TRUEAE_V54_EXT/Stock Game"),
            "DTrueAETRUEAE_V54_EXTStock_Game"
        );
        assert_eq!(
            path_safe(r"D:\TrueAE\TRUEAE_V54_EXT\Stock Game"),
            "DTrueAETRUEAE_V54_EXTStock_Game"
        );
        assert_eq!(path_safe("1.6.1170.0"), "1_6_1170_0");
    }

    #[test]
    fn redirect() {
        let roots = vec![PathBuf::from(r"D:\I\mods\SKSE64\Root")];
        let game = Path::new(r"D:\I\Stock Game");
        assert_eq!(
            redirect_binary(
                Path::new(r"D:\I\mods\skse64\root\skse64_loader.exe"),
                &roots,
                game
            ),
            Some(PathBuf::from(r"D:\I\Stock Game\skse64_loader.exe"))
        );
        assert_eq!(
            redirect_binary(Path::new(r"D:\I\Stock Game\SkyrimSE.exe"), &roots, game),
            None
        );
    }

    #[test]
    fn exclusions_setting() {
        assert_eq!(parse_exclusions(TRUEAE_EXCLUSIONS).len(), 7);
        assert_eq!(parse_exclusions(" a, ,b "), vec!["a", "b"]);
    }
}
