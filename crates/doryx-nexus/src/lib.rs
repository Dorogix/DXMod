//! DXMod's Nexus Mods client and download manager core (no UI, no Tauri).
//!
//! - `client` — Nexus API v1 (`https://api.nexusmods.com/v1`, game `skyrimspecialedition`):
//!   `users/validate`, mod info, mod files, file info, `download_link` (with the nxm `key` /
//!   `expires` for free accounts), `mods/updated.json`; and one API v2 GraphQL query
//!   (`https://api.nexusmods.com/v2/graphql`): the requirements a mod's page lists
//!   (`modRequirements.nexusRequirements`, game id 1704). Headers `apikey`, `Application-Name`,
//!   `Application-Version`, a User-Agent without personal data; the `x-rl-*` rate-limit headers
//!   and their reset times are recorded; a 429 pauses the client for the time Nexus named.
//!   Errors are Russian ([`NexusError`]). In debug builds and with the `qa` feature the API
//!   base can be pointed at a loopback test server with `DXMOD_NEXUS_API_BASE` (any other host
//!   is ignored; a release build ignores the variable).
//! - `credentials` — the API key lives only in the Windows Credential Manager
//!   (generic credential `DXMod/NexusApiKey`); [`ApiKey`] never prints itself.
//! - `nxm` — `nxm://skyrimspecialedition/mods/<mod>/files/<file>?key=..&expires=..&user_id=..`
//!   links and mod ids / page URLs.
//! - `manager` — the download queue (2 parallel transfers, `<name>.unfinished` while running,
//!   pause / resume with HTTP ranges, cancel, retry, MO2 `.meta` on completion, a file already
//!   in the downloads folder refused, job list persisted in DXMod's data folder).
//! - `updates` — update check of installed mods (`updated.json` feed + a cache, rate-limit
//!   friendly, a failing mod skipped for a day); latest versions the caller fixes (the starter
//!   pack) and a warning when the newest files name only another game version (`gameversion`).
//! - `translations` — «Русификатор-радар», stage B: Russian translations of installed mods
//!   through API v2 (page language, stemmed name search, requirement links), packed GraphQL
//!   requests under the complexity limit, a request budget per run, the classification
//!   «translation» / «maybe», the files and the version a translation is for.
//! - `pair_patches` — «Умные патчи», stage B: pair patches for one mod on a click (its requirers
//!   through API v2, the framework rule, forward checks of their requirements) and the pure
//!   classification against the build.
//! - `collections` — «Коллекции Nexus», stage E1: collection links, a revision through the public
//!   GraphQL query (no key sent, `viewAdultContent` never sent), the collection's own archive.
//! - `recipe_check` — «Рецепты», stage C: the pages a recipe links to and their files (API v2,
//!   packed requests, a budget per press); which file is meant is the app's question.
//! - `marks` — MO2 parity part 3: endorse / abstain, track / untrack one mod and the account's
//!   endorsement and tracking lists (the requests MO2 2.5 sends), only on the user's click.
//! - `meta` — the MO2 downloads `.meta` writer (QSettings format, MO2's key order).
//! - `md5` — the MD5 of a downloaded archive («Рецепты» E3 checks it against a collection's).
//! - `fetch` — one download transfer; download URLs are percent-encoded where Nexus gives them
//!   with spaces or non-ASCII letters (`fetch::request_uri`).

// A release build with the `qa` feature honours the test overrides (a loopback Nexus, another
// credential target) and must never ship: it compiles only with DXMOD_ALLOW_QA_RELEASE=1
// (build.rs). `tools/package-release.sh` builds without the feature.
#[cfg(all(feature = "qa", not(debug_assertions), not(dxmod_qa_release_allowed)))]
compile_error!(
    "the `qa` feature in a release build honours the Nexus test overrides and must not ship; \
     set DXMOD_ALLOW_QA_RELEASE=1 for a QA-only release build"
);

pub mod client;
pub mod collections;
pub mod credentials;
pub mod error;
pub mod fetch;
pub mod fsx;
pub mod gameversion;
pub mod manager;
pub mod marks;
pub mod md5;
pub mod meta;
#[cfg(any(test, feature = "mock"))]
pub mod mock;
pub mod nxm;
pub mod pair_patches;
pub mod recipe_check;
pub mod secret;
pub mod text;
pub mod translations;
pub mod types;
pub mod updates;

pub use client::{ClientConfig, GraphQlAnswer, GraphQlError, ModRequirement, NexusClient, RateLimits, ResolveRequest, Resolved, User};
pub use error::{MarkRefusal, NexusError};
pub use manager::{DownloadManager, Enqueue, Listener, ManagerConfig, Resolver};
pub use nxm::{NxmKey, NxmLink};
pub use secret::ApiKey;
pub use types::{
    DownloadJob, DownloadState, FileMeta, JobSource, ModUpdate, NexusAccount, NexusFile,
    NexusModInfo,
};

/// Nexus domain of the game (API paths, nxm links, site URLs).
pub const GAME_DOMAIN: &str = "skyrimspecialedition";
/// Nexus game id of Skyrim Special Edition (API v2).
pub const GAME_ID: i64 = 1704;
/// MO2's short game name written to `.meta` `gameName`.
pub const GAME_SHORT_NAME: &str = "SkyrimSE";
/// Production API base.
pub const DEFAULT_API_BASE: &str = "https://api.nexusmods.com/v1";
/// The Nexus site.
pub const SITE: &str = "https://www.nexusmods.com";
/// Page where the user creates a personal API key.
pub const API_KEY_PAGE: &str = "https://www.nexusmods.com/users/myaccount?tab=api";

/// `https://www.nexusmods.com/skyrimspecialedition/mods/<id>` (files tab optional).
pub fn mod_page_url(mod_id: i64, files_tab: bool) -> String {
    let tab = if files_tab { "?tab=files" } else { "" };
    format!("{SITE}/{GAME_DOMAIN}/mods/{mod_id}{tab}")
}

/// Result of every operation of this crate.
pub type Result<T> = std::result::Result<T, NexusError>;

/// Seconds since the Unix epoch.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod flow_tests;
