//! Windows integration: DXMod as the handler of `nxm://` links (the «Mod Manager Download»
//! button on Nexus Mods) and the links themselves.
//!
//! **Handler** ([`NxmHandler`], `getNxmHandler` / `setNxmHandler`). DXMod registers itself
//! only in the current user's classes, `HKCU\Software\Classes\nxm`: `(Default)` = `URL:NXM
//! Protocol`, `URL Protocol` = `""`, `DefaultIcon` = `"<exe>",0`, `shell\open\command` =
//! `"<running exe>" "%1"` (in `tauri dev` that is `target\debug\doryx-app.exe`). Only
//! `setNxmHandler`, an explicit user action, writes: a write to the real
//! `HKCU\Software\Classes` needs a [`UserCommand`], which only the Tauri command handler makes,
//! and is refused in every test or QA run (unit tests, a cargo test binary, `DXMOD_DATA_DIR`,
//! `DXMOD_REGISTRY_TEST_ROOT`): those read and write their own root
//! `HKCU\Software\DXModTest\<id>` instead ([`NxmRegistry::for_process`]). Turning it on first saves the whole
//! previous `nxm` key (every subkey and value, raw type and bytes) to `<data>\nxm-handler.json`;
//! turning it off puts that key back exactly, or removes DXMod's key when there was none. A key
//! another program took over in the meantime is left alone. `HKLM\Software\Classes\nxm` and the
//! shell's `UserChoice` / `UserChoiceLatest` for `nxm` are only read: a `UserChoice` naming
//! another program wins over HKCU, the HKLM key only applies when HKCU has no command.
//!
//! **Links** ([`parse_nxm_link`], [`NxmInbox`]). A link arrives as an argument of a cold
//! start, or from a second start that `tauri-plugin-single-instance` forwards to the running
//! window (the second process exits). Arguments are only parsed (scheme `nxm`, game name, a
//! strict URL character set: no quotes, spaces, `|`, `^`, `<>`...); nothing is executed. A
//! valid link waits in the inbox until the core is ready and an instance is open, then goes
//! to the download manager; the UI hears `nxm-link` with the link without its signed query
//! (`key`, `expires`, `user_id` never leave the core and never reach the log).
//!
//! One DXMod per data folder: with `DXMOD_DATA_DIR` (test and QA copies) the single-instance
//! scope gets a suffix from that folder ([`scope_single_instance`]), so such a copy neither
//! forwards to nor swallows the owner's window.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::error::{AppError, AppResult};
use crate::state::{Core, lock};

/// Event: DXMod received an `nxm://` link and the download manager queued it. Payload: the
/// link without query and fragment (`nxm://<game>/mods/<id>/files/<id>`). A collection link
/// (`nxm://<game>/collections/<slug>/revisions/<n>`) is not queued: it comes as it is and the
/// window opens «Коллекция Nexus» with it.
pub const EV_NXM_LINK: &str = "nxm-link";

/// Saved previous handler, next to `settings.json`.
pub const RECORD_FILE: &str = "nxm-handler.json";

/// Longest accepted link (real ones are ~150 characters).
pub const MAX_LINK_LEN: usize = 2048;

/// Links kept while waiting; the oldest is dropped beyond this.
pub const MAX_PENDING: usize = 16;

/// Task id of the notices about links.
const TASK_NXM: &str = "nxm-link";

/// Name of the protocol key.
const NXM: &str = "nxm";

// ===================================================================== links

/// A validated `nxm://` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxmLink {
    /// The link for the download manager: scheme and game lower-cased, the rest unchanged.
    pub url: String,
    /// Nexus game domain, e.g. `skyrimspecialedition`.
    pub game: String,
    /// `/mods/<id>`.
    pub mod_id: Option<u64>,
    /// `/mods/<id>/files/<id>`.
    pub file_id: Option<u64>,
}

impl NxmLink {
    /// The link without query and fragment: no signed `key`, safe for the log and the UI.
    pub fn public(&self) -> &str {
        self.url.split(['?', '#']).next().unwrap_or(&self.url)
    }

    /// A collection link (`nxm://<game>/collections/<slug>/revisions/<n>`): the window opens it, the
    /// download queue never takes it.
    pub fn is_collection(&self) -> bool {
        doryx_nexus::collections::is_collection_nxm(&self.url)
    }
}

/// Why an argument is not a usable `nxm://` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// Another scheme, or no `nxm://` prefix at all.
    NotNxm,
    TooLong,
    /// A character outside the URL set DXMod accepts (quotes, spaces, `|`, control...).
    BadChar(char),
    /// `%` not followed by two hex digits.
    BadEscape,
    /// Missing or malformed game name after `nxm://`.
    BadGame,
}

impl LinkError {
    /// Russian reason for the notice.
    pub fn message(&self) -> String {
        match self {
            LinkError::NotNxm => "это не nxm-ссылка".into(),
            LinkError::TooLong => format!("ссылка длиннее {MAX_LINK_LEN} символов"),
            LinkError::BadChar(c) if c.is_control() || c.is_whitespace() => {
                format!("недопустимый символ U+{:04X}", u32::from(*c))
            }
            LinkError::BadChar(c) => format!("недопустимый символ «{c}»"),
            LinkError::BadEscape => "неверная %-последовательность".into(),
            LinkError::BadGame => "нет имени игры после nxm://".into(),
        }
    }
}

/// URL characters DXMod accepts in a link: RFC 3986 unreserved and reserved characters,
/// except `'` (and everything else a shell or a command line could treat specially).
fn link_char_allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&()*+,;=%".contains(c)
}

/// Validates one command-line argument as an `nxm://` link. Nothing is trimmed or unquoted:
/// Windows hands the link over as one argument (`"%1"`), anything else is refused.
pub fn parse_nxm_link(arg: &str) -> Result<NxmLink, LinkError> {
    let prefix = arg.get(..6).ok_or(LinkError::NotNxm)?;
    if !prefix.eq_ignore_ascii_case("nxm://") {
        return Err(LinkError::NotNxm);
    }
    if arg.len() > MAX_LINK_LEN {
        return Err(LinkError::TooLong);
    }
    let bytes = arg.as_bytes();
    for (i, c) in arg.char_indices() {
        if !link_char_allowed(c) {
            return Err(LinkError::BadChar(c));
        }
        if c == '%'
            && !(bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit))
        {
            return Err(LinkError::BadEscape);
        }
    }
    let rest = &arg[6..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let game = &rest[..end];
    if game.is_empty()
        || game.len() > 64
        || !game
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(LinkError::BadGame);
    }
    let game = game.to_ascii_lowercase();
    let tail = &rest[end..];
    let path = tail.split(['?', '#']).next().unwrap_or_default();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let id = |s: &str| s.parse::<u64>().ok();
    let (mod_id, file_id) = match segments.as_slice() {
        [m, mod_id, f, file_id, ..]
            if m.eq_ignore_ascii_case("mods") && f.eq_ignore_ascii_case("files") =>
        {
            (id(mod_id), id(file_id))
        }
        [m, mod_id, ..] if m.eq_ignore_ascii_case("mods") => (id(mod_id), None),
        _ => (None, None),
    };
    Ok(NxmLink {
        url: format!("nxm://{game}{tail}"),
        game,
        mod_id,
        file_id,
    })
}

/// The arguments that are meant as `nxm` links (they start with `nxm:`, ignoring case and
/// leading quotes or spaces), each validated. Other arguments (flags, paths, other schemes)
/// are not links and are ignored. Pass the arguments without the exe path.
pub fn nxm_args<I, S>(args: I) -> Vec<Result<NxmLink, LinkError>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .filter(|a| {
            let a: &str = a.as_ref();
            let a = a.trim_start_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
            a.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("nxm:"))
        })
        .map(|a| parse_nxm_link(a.as_ref()))
        .collect()
}

// ===================================================================== inbox

/// What the download manager did with a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dispatch {
    /// Queued as a download job.
    Queued,
    /// A collection link (`nxm://<game>/collections/…`, «Add to Vortex» on the site): not queued,
    /// handed to the window as it is (it opens «Коллекция Nexus»).
    Collection,
    /// The download manager cannot take links yet: the link goes back to the inbox.
    NotYet,
    /// Refused (bad link for the game, no account...): reported, not retried.
    Failed(AppError),
}

/// Links waiting for the core: arrival order, no duplicates, at most [`MAX_PENDING`].
#[derive(Debug, Default)]
pub struct NxmInbox {
    pending: Mutex<VecDeque<NxmLink>>,
    /// One drain at a time, so links reach the download manager in arrival order.
    draining: Mutex<()>,
}

impl NxmInbox {
    /// Queues a link. Returns `false` when the same link is already waiting (double click).
    pub fn push(&self, link: NxmLink) -> bool {
        let mut q = lock(&self.pending);
        if q.iter().any(|l| l.url == link.url) {
            return false;
        }
        if q.len() >= MAX_PENDING {
            q.pop_front();
        }
        q.push_back(link);
        true
    }

    /// Number of waiting links.
    pub fn len(&self) -> usize {
        lock(&self.pending).len()
    }

    /// No link is waiting.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// When `can_dispatch` (the core is ready and an instance is open), hands the waiting
    /// links to `dispatch` in arrival order, including links that arrive meanwhile. A link
    /// the download manager cannot take yet goes back to the front and stops the drain.
    /// Returns what happened to each handed-over link.
    pub fn drain(
        &self,
        can_dispatch: bool,
        mut dispatch: impl FnMut(&NxmLink) -> Dispatch,
    ) -> Vec<(NxmLink, Dispatch)> {
        let mut done = Vec::new();
        if !can_dispatch {
            return done;
        }
        let _one = lock(&self.draining);
        loop {
            let Some(link) = lock(&self.pending).pop_front() else {
                break;
            };
            let result = dispatch(&link);
            if result == Dispatch::NotYet {
                let mut q = lock(&self.pending);
                if !q.iter().any(|l| l.url == link.url) {
                    q.push_front(link.clone());
                }
                done.push((link, result));
                break;
            }
            done.push((link, result));
        }
        done
    }
}

/// Managed Tauri state: the inbox of the running window.
#[derive(Debug, Default)]
pub struct NxmLinks {
    pub inbox: NxmInbox,
}

// ===================================================================== handler state

/// `NxmHandlerState` of the UI contract, plus three read-only findings the contract does not
/// show yet (extra JSON fields, ignored by the current UI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NxmHandlerState {
    /// `HKCU\Software\Classes\nxm` runs DXMod (this exe, or the command DXMod wrote earlier).
    pub registered: bool,
    /// What Windows runs for `nxm://` now: the `UserChoice` program if one is set, else the
    /// HKCU command, else the HKLM command.
    pub current_command: Option<String>,
    /// What nxm links ran before DXMod took over (back after turning it off); `null` when
    /// not registered or nothing ran them.
    pub previous_command: Option<String>,
    /// Exactly what `setNxmHandler(true)` writes as `shell\open\command`.
    pub dxmod_command: String,
    /// Russian warning when the HKCU key does not decide (a `UserChoice` names another
    /// program), `null` otherwise.
    pub override_warning: Option<String>,
    /// `HKLM\Software\Classes\nxm\shell\open\command` (read only).
    pub machine_command: Option<String>,
    /// `ProgId` of `UserChoiceLatest` / `UserChoice` for `nxm` (read only).
    pub user_choice_prog_id: Option<String>,
}

/// One registry value, raw: `type` is the `REG_*` code, `data` the bytes in base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: u32,
    pub data: String,
}

/// One key of a snapshot: path relative to the snapshot root (`""` = the root).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEntry {
    pub path: String,
    pub values: Vec<ValueEntry>,
}

/// A registry key with all its subkeys and values, parents before children.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySnapshot {
    pub keys: Vec<KeyEntry>,
}

impl KeySnapshot {
    /// Order-independent form for comparisons (Windows enumerates in its own order).
    pub fn normalized(&self) -> KeySnapshot {
        let mut keys = self.keys.clone();
        for k in &mut keys {
            k.values.sort_by_key(|v| v.name.to_lowercase());
        }
        keys.sort_by_key(|k| k.path.to_lowercase());
        KeySnapshot { keys }
    }

    /// The `(Default)` string of `shell\open\command`, if any.
    pub fn command(&self) -> Option<String> {
        let key = self
            .keys
            .iter()
            .find(|k| k.path.eq_ignore_ascii_case(r"shell\open\command"))?;
        let v = key.values.iter().find(|v| v.name.is_empty())?;
        reg_string(v.kind, &b64_decode(&v.data).ok()?)
    }
}

/// `<data>\nxm-handler.json`: what DXMod replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandlerRecord {
    pub version: u32,
    /// The command DXMod wrote: recognises DXMod's key after the exe moved.
    pub registered_command: String,
    /// What nxm links ran before (shown as `previousCommand`).
    pub previous_command: Option<String>,
    /// The whole previous `HKCU\Software\Classes\nxm`; `null` = there was none.
    pub previous_key: Option<KeySnapshot>,
    pub saved_at: String,
}

/// The key DXMod writes for `exe`.
pub fn dxmod_key(exe: &Path) -> KeySnapshot {
    let sz = |name: &str, s: &str| ValueEntry {
        name: name.into(),
        kind: REG_SZ_CODE,
        data: b64_encode(&sz_bytes(s)),
    };
    let exe = exe_text(exe);
    KeySnapshot {
        keys: vec![
            KeyEntry {
                path: String::new(),
                values: vec![sz("", "URL:NXM Protocol"), sz("URL Protocol", "")],
            },
            KeyEntry {
                path: "DefaultIcon".into(),
                values: vec![sz("", &format!("\"{exe}\",0"))],
            },
            KeyEntry {
                path: "shell".into(),
                values: Vec::new(),
            },
            KeyEntry {
                path: r"shell\open".into(),
                values: Vec::new(),
            },
            KeyEntry {
                path: r"shell\open\command".into(),
                values: vec![sz("", &dxmod_command(Path::new(&exe)))],
            },
        ],
    }
}

/// `"<exe>" "%1"`: what DXMod registers.
pub fn dxmod_command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe_text(exe))
}

/// The exe path as text, without a `\\?\` prefix.
fn exe_text(exe: &Path) -> String {
    let s = exe.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

/// Commands compare like Windows paths: case-insensitive, surrounding spaces ignored.
fn same_command(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

const REG_SZ_CODE: u32 = 1;
const REG_EXPAND_SZ_CODE: u32 = 2;

/// `REG_SZ` bytes: UTF-16LE with the terminating NUL.
fn sz_bytes(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Text of a `REG_SZ` / `REG_EXPAND_SZ` value (trailing NULs dropped); other types: `None`.
fn reg_string(kind: u32, bytes: &[u8]) -> Option<String> {
    if kind != REG_SZ_CODE && kind != REG_EXPAND_SZ_CODE {
        return None;
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..end]))
}

fn b64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn b64_decode(s: &str) -> Result<Vec<u8>, base64::DecodeError> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s)
}

// ===================================================================== registry

/// Which predefined root a [`RegPath`] starts at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    CurrentUser,
    LocalMachine,
}

/// A registry key: hive plus path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegPath {
    pub hive: Hive,
    pub path: String,
}

impl RegPath {
    pub fn new(hive: Hive, path: impl Into<String>) -> RegPath {
        RegPath {
            hive,
            path: path.into(),
        }
    }

    /// `self\rel`.
    fn join(&self, rel: &str) -> String {
        if rel.is_empty() {
            self.path.clone()
        } else {
            format!(r"{}\{rel}", self.path)
        }
    }
}

/// Prefix of every key a test or QA run may write: `HKCU\Software\DXModTest\<id>\...`.
pub const TEST_ROOT_PREFIX: &str = r"Software\DXModTest\";

/// Env variable of a QA run: its own registry root `HKCU\Software\DXModTest\<value>` (the
/// value is reduced to letters, digits, `-`, `_`, `.`).
pub const REGISTRY_TEST_ROOT_ENV: &str = "DXMOD_REGISTRY_TEST_ROOT";

/// Proof that a registry write comes from the user's own `setNxmHandler` click: only the Tauri
/// command handler (`commands::os_integration::set_nxm_handler`) makes one. Code outside this
/// crate (integration tests, other tools) cannot.
#[derive(Debug, Clone, Copy)]
pub struct UserCommand(());

impl UserCommand {
    /// For the `setNxmHandler` command handler only.
    pub(crate) fn from_ui() -> UserCommand {
        UserCommand(())
    }
}

/// A cargo test binary (`<name>-<16 hex>.exe`, in `deps\` or the newer `build\...\out\`), not
/// the app (`doryx-app.exe`, `DXMod.exe`).
fn is_test_binary(exe: &Path) -> bool {
    exe.file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.rsplit_once('-'))
        .is_some_and(|(_, hash)| {
            hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// This process is a test or QA run: a test build, a cargo test binary, or a copy started with
/// `DXMOD_DATA_DIR` / `DXMOD_REGISTRY_TEST_ROOT`. Such a run never writes the real
/// `HKCU\Software\Classes`.
pub fn is_test_or_qa_run() -> bool {
    cfg!(test)
        || std::env::var_os(REGISTRY_TEST_ROOT_ENV).is_some()
        || std::env::var_os("DXMOD_DATA_DIR").is_some()
        || std::env::current_exe().is_ok_and(|e| is_test_binary(&e))
}

/// Where the handler lives. [`NxmRegistry::system`] is the real one; tests and QA runs point
/// all three roots under `HKCU\Software\DXModTest\<id>` ([`NxmRegistry::test_root`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxmRegistry {
    /// Written: `HKCU\Software\Classes`.
    pub user_classes: RegPath,
    /// Read only: `HKLM\Software\Classes`.
    pub machine_classes: RegPath,
    /// Read only: `HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations`.
    pub url_associations: RegPath,
}

impl NxmRegistry {
    /// The real locations.
    pub fn system() -> NxmRegistry {
        NxmRegistry {
            user_classes: RegPath::new(Hive::CurrentUser, r"Software\Classes"),
            machine_classes: RegPath::new(Hive::LocalMachine, r"Software\Classes"),
            url_associations: RegPath::new(
                Hive::CurrentUser,
                r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations",
            ),
        }
    }

    /// A private root `HKCU\Software\DXModTest\<id>` (`Classes`, `Machine\Classes`,
    /// `UrlAssociations`) standing in for the three real locations.
    pub fn test_root(id: &str) -> NxmRegistry {
        let mut id: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(64)
            .collect();
        if id.trim_matches('.').is_empty() {
            id = "qa".into();
        }
        let base = format!("{TEST_ROOT_PREFIX}{id}");
        NxmRegistry {
            user_classes: RegPath::new(Hive::CurrentUser, format!(r"{base}\Classes")),
            machine_classes: RegPath::new(Hive::CurrentUser, format!(r"{base}\Machine\Classes")),
            url_associations: RegPath::new(Hive::CurrentUser, format!(r"{base}\UrlAssociations")),
        }
    }

    /// All three roots lie under `HKCU\Software\DXModTest\`.
    pub fn is_test_root(&self) -> bool {
        [&self.user_classes, &self.machine_classes, &self.url_associations]
            .iter()
            .all(|r| {
                r.hive == Hive::CurrentUser
                    && r.path.len() > TEST_ROOT_PREFIX.len()
                    && r.path[..TEST_ROOT_PREFIX.len()].eq_ignore_ascii_case(TEST_ROOT_PREFIX)
                    && !r.path.contains(r"\\")
            })
    }

    /// Where a process reads and writes the nxm handler: its own test root in a test or QA
    /// run (see [`registry_for`]), else the real locations.
    pub fn for_process() -> NxmRegistry {
        let test_root = std::env::var(REGISTRY_TEST_ROOT_ENV).ok();
        let data_dir = std::env::var_os("DXMOD_DATA_DIR").map(PathBuf::from);
        let harness = cfg!(test) || std::env::current_exe().is_ok_and(|e| is_test_binary(&e));
        registry_for(test_root.as_deref(), data_dir.as_deref(), harness)
    }

    /// The only gate to writing. A test root is always writable. The real
    /// `HKCU\Software\Classes` only with a [`UserCommand`] and never in a test or QA run
    /// ([`is_test_or_qa_run`]); any other location never.
    fn check_writable(&self, permit: Option<UserCommand>) -> AppResult<()> {
        if self.is_test_root() {
            return Ok(());
        }
        if *self != NxmRegistry::system() {
            return Err(AppError::new(
                "DXMod меняет обработчик nxm-ссылок только в HKCU\\Software\\Classes (или в \
                 тестовом разделе HKCU\\Software\\DXModTest).",
            ));
        }
        if permit.is_none() {
            return Err(AppError::new(
                "Реестр Windows меняется только по команде пользователя (переключатель nxm в \
                 настройках DXMod).",
            ));
        }
        if is_test_or_qa_run() {
            return Err(AppError::new(
                "Тестовый запуск DXMod не меняет настоящий обработчик nxm-ссылок \
                 (HKCU\\Software\\Classes\\nxm): тесты пишут только в HKCU\\Software\\DXModTest.",
            ));
        }
        Ok(())
    }

    /// `ProgId` the shell uses for `nxm` instead of the classes key: `UserChoiceLatest`
    /// (newer Windows 11) first, then `UserChoice`.
    pub fn user_choice(&self) -> AppResult<Option<String>> {
        for (key, value) in [
            (r"nxm\UserChoiceLatest\ProgId", "ProgId"),
            (r"nxm\UserChoice", "ProgId"),
        ] {
            if let Some(id) = reg::read_string(&self.url_associations, key, value)
                .map_err(|e| read_error(&self.url_associations, key, &e))?
                .filter(|id| !id.trim().is_empty())
            {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// `<root>\<prog_id>\shell\open\command` `(Default)`.
    pub fn command(&self, root: &RegPath, prog_id: &str) -> AppResult<Option<String>> {
        let key = format!(r"{prog_id}\shell\open\command");
        reg::read_string(root, &key, "").map_err(|e| read_error(root, &key, &e))
    }

    /// The whole `<user classes>\nxm` key, `None` when it does not exist.
    pub fn read_nxm(&self) -> AppResult<Option<KeySnapshot>> {
        reg::read_tree(&self.user_classes, NXM).map_err(|e| read_error(&self.user_classes, NXM, &e))
    }

    /// Replaces `<user classes>\nxm` with `key` (`None` = removes it). `permit`: see
    /// [`NxmRegistry::check_writable`].
    pub fn replace_nxm(&self, key: Option<&KeySnapshot>, permit: Option<UserCommand>) -> AppResult<()> {
        self.check_writable(permit)?;
        let write_error = |e: std::io::Error| {
            AppError::new(format!(
                "Не удалось изменить раздел реестра {}: {e}",
                full_name(&self.user_classes, NXM)
            ))
        };
        reg::delete_tree(&self.user_classes, NXM).map_err(write_error)?;
        if let Some(key) = key {
            reg::write_tree(&self.user_classes, NXM, key).map_err(write_error)?;
        }
        Ok(())
    }
}

/// The registry of a process: `DXMOD_REGISTRY_TEST_ROOT` names its test root; a copy with its
/// own `DXMOD_DATA_DIR` (tests, QA, a first-run check) gets `data-<hash of that folder>`; a test
/// harness gets `harness-<pid>`; only the normal app uses the real locations.
pub fn registry_for(test_root: Option<&str>, data_dir: Option<&Path>, harness: bool) -> NxmRegistry {
    if let Some(id) = test_root {
        return NxmRegistry::test_root(id);
    }
    if let Some(dir) = data_dir {
        let scoped = scoped_identifier("data", dir);
        return NxmRegistry::test_root(&scoped.replace(".data-", "-"));
    }
    if harness {
        return NxmRegistry::test_root(&format!("harness-{}", std::process::id()));
    }
    NxmRegistry::system()
}

fn full_name(root: &RegPath, rel: &str) -> String {
    let hive = match root.hive {
        Hive::CurrentUser => "HKCU",
        Hive::LocalMachine => "HKLM",
    };
    format!(r"{hive}\{}", root.join(rel))
}

fn read_error(root: &RegPath, rel: &str, e: &std::io::Error) -> AppError {
    AppError::new(format!(
        "Не удалось прочитать раздел реестра {}: {e}",
        full_name(root, rel)
    ))
}

/// Raw registry access (winreg).
#[cfg(windows)]
mod reg {
    use std::borrow::Cow;
    use std::io;

    use winreg::RegKey;
    use winreg::RegValue;
    use winreg::enums::*;

    use super::{Hive, KeyEntry, KeySnapshot, RegPath, ValueEntry, b64_decode, b64_encode};

    /// Snapshot limits: the nxm key has 5 keys and 4 values; anything huge is not a handler.
    const MAX_KEYS: usize = 64;
    const MAX_VALUES: usize = 256;
    const MAX_DEPTH: usize = 8;

    fn hive(root: &RegPath) -> RegKey {
        RegKey::predef(match root.hive {
            Hive::CurrentUser => HKEY_CURRENT_USER,
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
        })
    }

    fn open(root: &RegPath, rel: &str) -> io::Result<Option<RegKey>> {
        match hive(root).open_subkey_with_flags(root.join(rel), KEY_READ) {
            Ok(k) => Ok(Some(k)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// A string value (`""` = `(Default)`); `None` when the key or value is missing or not
    /// a string.
    pub fn read_string(root: &RegPath, rel: &str, name: &str) -> io::Result<Option<String>> {
        let Some(key) = open(root, rel)? else {
            return Ok(None);
        };
        match key.get_raw_value(name) {
            Ok(v) => Ok(super::reg_string(v.vtype as u32, &v.bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn reg_type(code: u32) -> Option<RegType> {
        Some(match code {
            0 => REG_NONE,
            1 => REG_SZ,
            2 => REG_EXPAND_SZ,
            3 => REG_BINARY,
            4 => REG_DWORD,
            5 => REG_DWORD_BIG_ENDIAN,
            6 => REG_LINK,
            7 => REG_MULTI_SZ,
            8 => REG_RESOURCE_LIST,
            9 => REG_FULL_RESOURCE_DESCRIPTOR,
            10 => REG_RESOURCE_REQUIREMENTS_LIST,
            11 => REG_QWORD,
            _ => return None,
        })
    }

    fn too_big() -> io::Error {
        io::Error::other("раздел слишком большой для обработчика ссылок")
    }

    fn walk(key: &RegKey, rel: &str, depth: usize, out: &mut Vec<KeyEntry>, values: &mut usize) -> io::Result<()> {
        if depth > MAX_DEPTH || out.len() >= MAX_KEYS {
            return Err(too_big());
        }
        let mut entry = KeyEntry {
            path: rel.to_string(),
            values: Vec::new(),
        };
        for v in key.enum_values() {
            let (name, value) = v?;
            *values += 1;
            if *values > MAX_VALUES {
                return Err(too_big());
            }
            entry.values.push(ValueEntry {
                name,
                kind: value.vtype as u32,
                data: b64_encode(&value.bytes),
            });
        }
        out.push(entry);
        let names: Vec<String> = key.enum_keys().collect::<io::Result<_>>()?;
        for name in names {
            let child = key.open_subkey_with_flags(&name, KEY_READ)?;
            let child_rel = if rel.is_empty() {
                name
            } else {
                format!(r"{rel}\{name}")
            };
            walk(&child, &child_rel, depth + 1, out, values)?;
        }
        Ok(())
    }

    /// The key `root\name` with everything below it; `None` when it does not exist.
    pub fn read_tree(root: &RegPath, name: &str) -> io::Result<Option<KeySnapshot>> {
        let Some(key) = open(root, name)? else {
            return Ok(None);
        };
        let mut keys = Vec::new();
        walk(&key, "", 0, &mut keys, &mut 0)?;
        Ok(Some(KeySnapshot { keys }))
    }

    /// Removes `root\name` with everything below it (missing is fine).
    pub fn delete_tree(root: &RegPath, name: &str) -> io::Result<()> {
        let base = hive(root);
        let path = root.join(name);
        match base.delete_subkey_all(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        // RegDeleteTreeW removes the key itself too; make sure, without failing on "gone".
        match base.delete_subkey(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Creates `root\name` from `snapshot` (keys parents first, values raw).
    pub fn write_tree(root: &RegPath, name: &str, snapshot: &KeySnapshot) -> io::Result<()> {
        let base = hive(root);
        for entry in &snapshot.keys {
            let rel = if entry.path.is_empty() {
                name.to_string()
            } else {
                format!(r"{name}\{}", entry.path)
            };
            let (key, _) = base.create_subkey_with_flags(root.join(&rel), KEY_WRITE)?;
            for v in &entry.values {
                let vtype = reg_type(v.kind).ok_or_else(|| {
                    io::Error::other(format!("неизвестный тип значения {}", v.kind))
                })?;
                let bytes = b64_decode(&v.data).map_err(io::Error::other)?;
                key.set_raw_value(
                    &v.name,
                    &RegValue {
                        bytes: Cow::Owned(bytes),
                        vtype,
                    },
                )?;
            }
        }
        Ok(())
    }
}

/// Non-Windows builds have no registry: reads find nothing, writes fail.
#[cfg(not(windows))]
mod reg {
    use std::io;

    use super::{KeySnapshot, RegPath};

    pub fn read_string(_: &RegPath, _: &str, _: &str) -> io::Result<Option<String>> {
        Ok(None)
    }
    pub fn read_tree(_: &RegPath, _: &str) -> io::Result<Option<KeySnapshot>> {
        Ok(None)
    }
    pub fn delete_tree(_: &RegPath, _: &str) -> io::Result<()> {
        Err(io::Error::other("only on Windows"))
    }
    pub fn write_tree(_: &RegPath, _: &str, _: &KeySnapshot) -> io::Result<()> {
        Err(io::Error::other("only on Windows"))
    }
}

// ===================================================================== handler

/// The nxm handler of one DXMod copy: registry roots, its record file and its exe.
#[derive(Debug, Clone)]
pub struct NxmHandler {
    pub reg: NxmRegistry,
    pub record_path: PathBuf,
    pub exe: PathBuf,
}

/// What the registry says right now.
struct View {
    record: AppResult<Option<HandlerRecord>>,
    ours: bool,
    effective: Option<String>,
    warning: Option<String>,
    machine: Option<String>,
    choice: Option<String>,
}

impl NxmHandler {
    /// The registry of this process ([`NxmRegistry::for_process`]: the real one, or its test
    /// root in a test or QA run), the running exe and `<data_dir>\nxm-handler.json`.
    pub fn for_app(data_dir: &Path) -> AppResult<NxmHandler> {
        let exe = std::env::current_exe().map_err(|e| {
            AppError::new(format!("Не удалось определить путь к программе DXMod: {e}"))
        })?;
        Ok(NxmHandler {
            reg: NxmRegistry::for_process(),
            record_path: data_dir.join(RECORD_FILE),
            exe,
        })
    }

    /// `dxmodCommand`.
    pub fn dxmod_command(&self) -> String {
        dxmod_command(&self.exe)
    }

    /// The saved record: `Ok(None)` when there is none, an error when it is damaged.
    pub fn load_record(&self) -> AppResult<Option<HandlerRecord>> {
        let bytes = match std::fs::read(&self.record_path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(AppError::new(format!(
                    "Не удалось прочитать {}: {e}",
                    self.record_path.display()
                )));
            }
        };
        serde_json::from_slice(&bytes).map(Some).map_err(|e| {
            AppError::new(format!(
                "Файл {} повреждён ({e}): прежний обработчик nxm-ссылок неизвестен, DXMod не \
                 меняет реестр. Исправьте или удалите этот файл.",
                self.record_path.display()
            ))
        })
    }

    fn save_record(&self, record: &HandlerRecord) -> AppResult<()> {
        let json = serde_json::to_vec_pretty(record)
            .map_err(|e| AppError::new(format!("Не удалось сохранить прежний обработчик: {e}")))?;
        if let Some(dir) = self.record_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                AppError::new(format!("Не удалось создать папку {}: {e}", dir.display()))
            })?;
        }
        doryx_core::fsutil::atomic_write(&self.record_path, &json).map_err(|e| {
            AppError::new(format!(
                "Не удалось сохранить прежний обработчик в {}: {e}",
                self.record_path.display()
            ))
        })
    }

    fn remove_record(&self) -> AppResult<()> {
        match std::fs::remove_file(&self.record_path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AppError::new(format!(
                "Не удалось удалить {}: {e}",
                self.record_path.display()
            ))),
        }
    }

    fn read_view(&self) -> AppResult<View> {
        let user = self.reg.command(&self.reg.user_classes, NXM)?;
        let machine = self.reg.command(&self.reg.machine_classes, NXM)?;
        let choice = self.reg.user_choice()?;
        let record = self.load_record();
        let dxmod = self.dxmod_command();
        let ours = user.as_deref().is_some_and(|c| {
            same_command(c, &dxmod)
                || matches!(&record, Ok(Some(r)) if same_command(c, &r.registered_command))
        });
        let (effective, warning) = match choice.as_deref() {
            Some(p) if !p.eq_ignore_ascii_case(NXM) => {
                let cmd = match self.reg.command(&self.reg.user_classes, p)? {
                    Some(c) => Some(c),
                    None => self.reg.command(&self.reg.machine_classes, p)?,
                };
                let warning = format!(
                    "Windows открывает nxm-ссылки программой, выбранной в «Приложениях по \
                     умолчанию» (UserChoice: {p}), а не записью HKCU\\Software\\Classes\\nxm. \
                     Чтобы ссылки шли в DXMod, выберите DXMod для nxm в «Параметры → Приложения \
                     → Приложения по умолчанию»."
                );
                (cmd, Some(warning))
            }
            _ => (user.clone().or_else(|| machine.clone()), None),
        };
        Ok(View {
            record,
            ours,
            effective,
            warning,
            machine,
            choice,
        })
    }

    fn state_of(&self, view: View) -> NxmHandlerState {
        let previous_command = match (&view.record, view.ours) {
            (Ok(Some(r)), true) => r.previous_command.clone(),
            _ => None,
        };
        NxmHandlerState {
            registered: view.ours,
            current_command: view.effective,
            previous_command,
            dxmod_command: self.dxmod_command(),
            override_warning: view.warning,
            machine_command: view.machine,
            user_choice_prog_id: view.choice,
        }
    }

    /// `getNxmHandler`: reads only.
    pub fn state(&self) -> AppResult<NxmHandlerState> {
        let view = self.read_view()?;
        Ok(self.state_of(view))
    }

    /// `setNxmHandler`. Returns the new state and whether the registry changed. `permit`: the
    /// user's click ([`UserCommand`]); a test root needs none, the real key cannot be written
    /// without it.
    pub fn set(&self, enabled: bool, permit: Option<UserCommand>) -> AppResult<(NxmHandlerState, bool)> {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _one = lock(&ONE_AT_A_TIME);
        self.reg.check_writable(permit)?;
        let view = self.read_view()?;
        let changed = if enabled {
            self.enable(view, permit)?
        } else {
            self.disable(view, permit)?
        };
        Ok((self.state()?, changed))
    }

    fn enable(&self, view: View, permit: Option<UserCommand>) -> AppResult<bool> {
        let dxmod = self.dxmod_command();
        let target = dxmod_key(&self.exe);
        if view.ours {
            // Already DXMod's: keep the saved previous key, follow a moved exe.
            match view.record {
                Ok(Some(mut r)) if r.registered_command != dxmod => {
                    r.registered_command = dxmod;
                    self.save_record(&r)?;
                }
                Ok(Some(_)) => {}
                Ok(None) => self.save_record(&HandlerRecord {
                    version: 1,
                    registered_command: dxmod,
                    previous_command: None,
                    previous_key: None,
                    saved_at: now_text(),
                })?,
                // A damaged record stays for the owner to look at; the key is DXMod's anyway.
                Err(_) => {}
            }
            let current = self.reg.read_nxm()?;
            if current.map(|k| k.normalized()) == Some(target.normalized()) {
                return Ok(false);
            }
            self.reg.replace_nxm(Some(&target), permit)?;
            return Ok(true);
        }
        let previous_key = self.reg.read_nxm()?;
        self.save_record(&HandlerRecord {
            version: 1,
            registered_command: dxmod,
            previous_command: view.effective,
            previous_key: previous_key.clone(),
            saved_at: now_text(),
        })?;
        if let Err(e) = self.reg.replace_nxm(Some(&target), permit) {
            // Put the previous key back; the record goes only when that worked.
            if self.reg.replace_nxm(previous_key.as_ref(), permit).is_ok() {
                let _ = self.remove_record();
            }
            return Err(e);
        }
        Ok(true)
    }

    fn disable(&self, view: View, permit: Option<UserCommand>) -> AppResult<bool> {
        if !view.ours {
            // Nothing of DXMod's to undo (never on, or another program took nxm over since):
            // the registry is left alone, a stale record goes.
            if matches!(view.record, Ok(Some(_))) {
                self.remove_record()?;
            }
            return Ok(false);
        }
        // A damaged record: refuse rather than guess what to restore.
        let record = view.record?;
        let previous = record.as_ref().and_then(|r| r.previous_key.as_ref());
        self.reg.replace_nxm(previous, permit)?;
        self.remove_record()?;
        Ok(true)
    }
}

fn now_text() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}

/// Tells Explorer that associations changed (what installers do after writing a protocol).
#[cfg(windows)]
fn notify_association_changed() {
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    // SAFETY: SHCNE_ASSOCCHANGED takes no items; both item pointers may be null.
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}

#[cfg(not(windows))]
fn notify_association_changed() {}

impl Core {
    /// `getNxmHandler`: the current nxm handler, read only (HKCU, HKLM, UserChoice; a test or
    /// QA run reads its own test root).
    pub fn get_nxm_handler(&self) -> AppResult<NxmHandlerState> {
        NxmHandler::for_app(&self.paths.data_dir)?.state()
    }

    /// `setNxmHandler`: explicit user action only (`permit` comes from the command handler).
    /// `true` saves the previous `HKCU\Software\Classes\nxm` to `<data>\nxm-handler.json` and
    /// registers this exe; `false` restores that key exactly (or removes DXMod's key when there
    /// was none). A test or QA run changes only its test root.
    pub fn set_nxm_handler(&self, enabled: bool, permit: UserCommand) -> AppResult<NxmHandlerState> {
        let handler = NxmHandler::for_app(&self.paths.data_dir)?;
        match handler.set(enabled, Some(permit)) {
            Ok((state, changed)) => {
                if changed {
                    notify_association_changed();
                }
                self.log(&format!(
                    "nxm handler {}: changed={changed}, current={:?}, previous={:?}",
                    if enabled { "on" } else { "off" },
                    state.current_command,
                    state.previous_command
                ));
                Ok(state)
            }
            Err(e) => {
                self.log(&format!(
                    "nxm handler {} failed: {e}",
                    if enabled { "on" } else { "off" }
                ));
                Err(e)
            }
        }
    }
}

// ===================================================================== single instance

/// Single-instance scope for a copy started with `DXMOD_DATA_DIR`: the app identifier plus a
/// hash of that folder (case and trailing separators ignored). The plugin names its mutex
/// and message window after the identifier, so copies with their own data folder (tests, QA,
/// a first-run check) never forward to, or swallow, the owner's DXMod. The window's WebView2
/// folder does not depend on it: it is `<data dir>\webview` (see `main_window` in `lib.rs`),
/// unless `WEBVIEW2_USER_DATA_FOLDER` says otherwise.
pub fn scoped_identifier(base: &str, data_dir: &Path) -> String {
    let key = data_dir
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{base}.data-{h:016x}")
}

/// Applies [`scoped_identifier`] when `DXMOD_DATA_DIR` is set; the normal install keeps the
/// identifier from `tauri.conf.json`. Call before the context is handed to Tauri.
pub fn scope_single_instance<R: tauri::Runtime>(context: &mut tauri::Context<R>) {
    if let Some(dir) = std::env::var_os("DXMOD_DATA_DIR") {
        let id = scoped_identifier(&context.config().identifier, Path::new(&dir));
        context.config_mut().identifier = id;
    }
}

/// `tauri-plugin-single-instance`; register it before every other plugin. A second start
/// hands its arguments to [`on_second_instance`] here and exits.
pub fn single_instance_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_single_instance::init(|app, argv, _cwd| on_second_instance(app, argv))
}

/// Restores (if minimised), shows and focuses the main window.
fn bring_to_front(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.show();
    let _ = window.set_focus();
}

/// Second start (main thread, inside the plugin's window message: nothing slow here).
fn on_second_instance(app: &AppHandle, argv: Vec<String>) {
    bring_to_front(app);
    let (Some(core), Some(links)) = (app.try_state::<Arc<Core>>(), app.try_state::<NxmLinks>())
    else {
        return;
    };
    if accept_args(&core, &links.inbox, argv.iter().skip(1), "second start") > 0 {
        flush_links(app);
    }
}

/// Validates the link arguments and queues the good ones; returns how many were queued.
fn accept_args<I, S>(core: &Arc<Core>, inbox: &NxmInbox, args: I, source: &str) -> usize
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut queued = 0;
    for parsed in nxm_args(args) {
        match parsed {
            Ok(link) => {
                core.log(&format!("nxm link received ({source}): {}", link.public()));
                if inbox.push(link) {
                    queued += 1;
                }
            }
            Err(e) => {
                core.log(&format!("nxm link refused ({source}): {}", e.message()));
                core.announce_done(
                    TASK_NXM,
                    "Ссылка nxm отклонена",
                    Some(format!("DXMod не принял ссылку: {}.", e.message())),
                    crate::api::TaskOutcome::Failed,
                );
            }
        }
    }
    queued
}

/// Startup: keeps the inbox in the app state and queues `nxm://` arguments of this start.
/// They are handed over once the core is ready and an instance is open.
pub fn setup(app: &AppHandle, core: &Arc<Core>) {
    app.manage(NxmLinks::default());
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if let Some(links) = app.try_state::<NxmLinks>()
        && accept_args(core, &links.inbox, &args, "start") > 0
    {
        flush_links(app);
    }
}

/// Hands waiting links to the download manager on a background thread (no-op when none
/// wait). Called after a link arrives and after an instance was opened.
pub fn flush_links<R: Runtime>(app: &AppHandle<R>) {
    if app.try_state::<NxmLinks>().is_none_or(|l| l.inbox.is_empty()) {
        return;
    }
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("dxmod-nxm".into())
        .spawn(move || flush_now(&app));
}

fn flush_now<R: Runtime>(app: &AppHandle<R>) {
    let (Some(core), Some(links)) = (app.try_state::<Arc<Core>>(), app.try_state::<NxmLinks>())
    else {
        return;
    };
    let core = core.inner().clone();
    core.wait_ready();
    let has_instance = core.with_session(|_| Ok(())).is_ok();
    let results = links
        .inbox
        .drain(has_instance, |link| start_download(&core, link));
    let mut not_yet = false;
    for (link, result) in results {
        match result {
            Dispatch::Queued => {
                core.log(&format!("nxm link queued: {}", link.public()));
                let _ = app.emit(EV_NXM_LINK, link.public());
            }
            Dispatch::Collection => {
                core.log(&format!("nxm collection link handed to the window: {}", link.public()));
                let _ = app.emit(EV_NXM_LINK, link.public());
            }
            Dispatch::NotYet => not_yet = true,
            Dispatch::Failed(e) => {
                core.log(&format!("nxm link not queued: {} ({e})", link.public()));
                core.announce_done(
                    TASK_NXM,
                    "Ссылка Nexus не принята",
                    Some(e.to_string()),
                    crate::api::TaskOutcome::Failed,
                );
            }
        }
    }
    let waiting = links.inbox.len();
    if waiting == 0 {
        return;
    }
    core.log(&format!("nxm links waiting: {waiting}"));
    let detail = if !has_instance {
        "Откройте сборку — загрузка начнётся сама."
    } else if not_yet {
        "Менеджер загрузок ещё не готов: ссылка ждёт в очереди DXMod."
    } else {
        "Ссылка ждёт в очереди DXMod."
    };
    core.announce_done(
        TASK_NXM,
        "Ссылка Nexus ждёт",
        Some(detail.into()),
        crate::api::TaskOutcome::Done,
    );
}

/// Hands one link to the download manager ([`Core::start_nxm_download`]: game, expiry and
/// account checks, then the queue). A refused link is reported and dropped.
fn start_download(core: &Arc<Core>, link: &NxmLink) -> Dispatch {
    if link.is_collection() {
        return Dispatch::Collection;
    }
    match core.start_nxm_download(&link.url) {
        Ok(_) => Dispatch::Queued,
        Err(e) => Dispatch::Failed(e),
    }
}

#[cfg(test)]
mod tests;
