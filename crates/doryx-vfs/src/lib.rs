//! usvfs bindings and launch pipeline for DXMod (see docs/research-mo2.md sections 1 and 3).
//!
//! - [`Vfs`]: the process-wide usvfs controller (load DLL, create VFS, skip lists, links,
//!   hooked process list, dump, log drain). One per process; disconnects on drop.
//! - [`MappingPlan`]: ordered mappings, [`MappingPlan::mo2_compatible`] reproduces MO2's order;
//!   [`Vfs::apply_plan`] / [`Vfs::apply_plan_async`] apply it with progress and cancellation.
//! - [`launch()`]: hooked start with MO2's spawn and job-tree wait, non-blocking [`LaunchHandle`];
//!   executables under `mods\` go through `doryx-launch.exe`.
//! - [`RootDeployer`]: Root Builder link-mode parity with crash recovery.
//!
//! Windows x64 only.
#![cfg(windows)]

mod apply;
mod error;
mod exclusions;
mod ffi;
mod fsutil;
mod job;
mod launch;
mod params;
pub mod paths;
mod plan;
mod root;
mod vfs;
mod wide;

pub use apply::{ApplyFailure, ApplyProgress, ApplyStats, ApplyTask};
pub use error::{Error, Result};
pub use exclusions::Exclusions;
pub use fsutil::is_dxmod_temp;
pub use ffi::{USVFS_FILES, linkflag};
pub use job::{
    Job, ProcessInfo, STEAM_PROCESSES, WaitEnd, is_steam_process, pids_by_name, running_processes,
};
pub use launch::{
    DEFAULT_STEAM_APP_ID, HELPER_EXE, LaunchHandle, LaunchOutcome, LaunchSpec, LaunchStatus,
    PreparedLaunch, ProcessExit, Virtualize, launch, prepare,
};
pub use params::{CrashDumpType, LogLevel, MO2_INSTANCE_NAME, VfsParams};
pub use plan::{LocalSaves, Mapping, MappingPlan, Mo2PlanInput, PluginLists, ProfileInis};
pub use root::{
    ClearReport, DeployMethod, DeployReport, ROOT_BUILDER_DEFAULT_EXCLUSIONS, RootConfig,
    RootDeployer, RootFile, RootPlan, TRUEAE_EXCLUSIONS, mo2_root_build, parse_exclusions,
    path_safe, redirect_binary,
};
pub use vfs::{ForcedLibrary, MO2_DEFAULT_BLACKLIST, Vfs, VfsConfig};
pub use wide::normalize_path;
