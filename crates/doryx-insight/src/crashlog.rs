//! Crash logs: a full parse of CrashLoggerSSE / AE v1.x logs (`crash-*.log`, older and newer
//! layouts) and of .NET Script Framework logs (`Crash_*.txt`), then the analysis DXMod's
//! «Охотник на виновника вылета» needs:
//!
//! - the **signature** of the crash: the crashing module + offset (`SkyrimSE.exe+02B789A`,
//!   `skse64_1_6_1170.dll+005D626`); when the exception address is outside every module (a call
//!   through a broken pointer) the first module frame of the call stack is used instead:
//!   `(вне модулей) ← SkyrimSE.exe+014AD8D`;
//! - **suspects** with explainable weights (0..1) and a Russian line of evidence each:
//!   the crashing DLL, mod DLLs in the probable call stack (stronger near the top), DLLs found
//!   only by the stack scan (weak), plugins of the relevant objects and the plugins that edit them
//!   last, meshes and scripts named in the relevant objects, registers and stack. Pieces of
//!   evidence for the same thing are merged as the strongest one plus 0.1 for each further
//!   *kind* of evidence (repeats of one kind add nothing); a suspect seen only in objects,
//!   registers, the stack or Papyrus traces stays at or below 0.5. When the mesh loader crashed,
//!   the mesh the log names rises to 0.7; when the memory allocator crashed (memory damaged
//!   earlier), every suspect is capped at 0.3 and marked as a weak clue;
//! - a short Russian **probable cause** from a small table of rules that each check something the
//!   log really shows (a crash in SKSE while saving with an overstressed Papyrus VM, an actor
//!   loaded in the background with a null pointer, a mesh loader, a plugin DLL, ...). When no rule
//!   matches, the text says that the cause is unknown — nothing is invented.
//!
//! Mapping suspects to the mods that provide them (VFS winners) is the app's job: every suspect
//! carries the Data-relative path to look up (`lookup`).

use serde::{Deserialize, Serialize};

/// Version of the analysis ([`analyze`]: parser, signature, suspects and their weights, causes).
/// **Bump it with every change that can change an [`Analysis`]** — the app's cache of analysed
/// logs (`<data>\cache\crashes`) is keyed by it, so old results are recomputed automatically.
/// 2: weights merged as max + 0.1 per evidence kind, weak-only cap, allocator cap (16.11).
/// 3: [`Analysis::papyrus_overload`] (Overstressed + a frozen VM) for «Пульс Papyrus» (16.11).
/// 4: the parser reads `C++ EXCEPTION`, `SYSTEM SPECS`, the Address Library ID of each frame and
///    the plugin counts («База известных вылетов», 19.11).
pub const ANALYZER_VERSION: u32 = 4;

/// Base game masters: never a suspect by themselves.
pub const BASE_PLUGINS: [&str; 5] = [
    "skyrim.esm",
    "update.esm",
    "dawnguard.esm",
    "hearthfires.esm",
    "dragonborn.esm",
];

/// Windows, C runtime, graphics API and overlay modules: never the culprit by themselves.
const SYSTEM_MODULES: &[&str] = &[
    "ntdll.dll",
    "kernelbase.dll",
    "kernel32.dll",
    "ucrtbase.dll",
    "msvcp140.dll",
    "msvcp140_1.dll",
    "msvcp140_2.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "user32.dll",
    "win32u.dll",
    "gdi32.dll",
    "gdi32full.dll",
    "combase.dll",
    "ole32.dll",
    "oleaut32.dll",
    "rpcrt4.dll",
    "shell32.dll",
    "shcore.dll",
    "advapi32.dll",
    "sechost.dll",
    "bcrypt.dll",
    "ws2_32.dll",
    "coremessaging.dll",
    "windows.storage.dll",
    "d3d11.dll",
    "d3d12.dll",
    "d3d12core.dll",
    "dxgi.dll",
    "dxcore.dll",
    "d3dcompiler_47.dll",
    "xinput1_3.dll",
    "x3daudio1_7.dll",
    "xaudio2_7.dll",
    "dinput8.dll",
    "steam_api64.dll",
    "gameoverlayrenderer64.dll",
    "discordhook64.dll",
    "nvspcap64.dll",
    "rtsshooks64.dll",
];

/// Graphics driver modules (a crash inside them is a driver / GPU problem).
const DRIVER_PREFIXES: &[&str] = &[
    "nvwgf2um",
    "nvd3dum",
    "nvldumd",
    "nvoglv",
    "amdxx64",
    "atidxx64",
    "amdxc64",
    "aticfx64",
    "igd10iumd",
    "igd12umd",
    "igdumdim",
];

/// Format of a parsed log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogFormat {
    /// CrashLoggerSSE / AE v1.x (any layout).
    CrashLogger,
    /// .NET Script Framework.
    NetScriptFramework,
    /// Not a crash log DXMod knows.
    #[default]
    Unknown,
}

/// `Access Violation: Tried to read memory at 0x...` plus Crash Logger's analysis.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccessViolation {
    /// `read`, `write` or `execute`.
    pub kind: Option<String>,
    pub address: Option<String>,
    /// `rcx` of `Base Register: rcx = 0x0000000000000000 (likely invalid)`.
    pub base_register: Option<String>,
    pub base_value: Option<u64>,
}

/// One line of `POSSIBLE RELEVANT OBJECTS` (or an NSF relevant object).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelevantObject {
    /// `RDI`, `RSP+60`.
    pub location: String,
    /// `Character*`, `BSFadeNode*` (NSF: `Character`).
    pub type_name: String,
    /// `Кролик`, `skeleton.nif`.
    pub name: Option<String>,
    /// `0x0006E296`.
    pub form_id: Option<u32>,
    /// `Skyrim.esm` of `("Skyrim.esm")`.
    pub plugin: Option<String>,
    /// A file path of the object (`("dyndolod\lod\...\x.nif")`).
    pub path: Option<String>,
    /// Plugins of related forms (NSF: the base form's file).
    pub related: Vec<String>,
}

/// One frame of the call stack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    pub index: u32,
    /// `[P]` (or a «probable» call stack of an older layout) vs `[S]` (stack scan).
    pub probable: bool,
    pub module: Option<String>,
    /// Upper-case hex, 7 digits (`02B789A`).
    pub offset: Option<String>,
    /// What follows the module+offset (instruction, function name, source line).
    pub detail: String,
    /// Address Library ID of the function (`-> 18978+0x5A` of Crash Logger 1.x on the game exe).
    pub al_id: Option<u32>,
    /// Offset inside that function (`0x5A`).
    pub al_off: Option<u32>,
}

/// The `C++ EXCEPTION` section: `Type: (std::system_error*)`, `Info: …`,
/// `Throw Location: JContainers64.dll+018BF04`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CppException {
    /// `std::system_error`, `boost::filesystem::filesystem_error` (without the `*`).
    pub type_name: Option<String>,
    pub info: Option<String>,
    /// Module and offset of the throw location.
    pub thrower: Option<String>,
    pub thrower_offset: Option<String>,
}

/// The memory part of `SYSTEM SPECS`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSpecs {
    /// `PHYSICAL MEMORY: 22.39 GB/31.15 GB`.
    pub ram_used_gb: Option<f64>,
    pub ram_total_gb: Option<f64>,
    /// `GPU MEMORY: 8.31/14.87 GB`.
    pub vram_used_gb: Option<f64>,
    pub vram_total_gb: Option<f64>,
    /// `PROCESS MEMORY: … Private: 16687.18 MB`.
    pub private_mb: Option<f64>,
    /// `GPU #1: Nvidia NVIDIA GeForce RTX 5070 Ti`.
    pub gpus: Vec<String>,
}

impl SystemSpecs {
    /// Share of RAM in use (0..1).
    pub fn ram_share(&self) -> Option<f64> {
        share(self.ram_used_gb, self.ram_total_gb)
    }

    /// Share of video memory in use (0..1).
    pub fn vram_share(&self) -> Option<f64> {
        share(self.vram_used_gb, self.vram_total_gb)
    }
}

fn share(used: Option<f64>, total: Option<f64>) -> Option<f64> {
    match (used, total) {
        (Some(u), Some(t)) if t > 0.0 && u >= 0.0 => Some(u / t),
        _ => None,
    }
}

/// Plugin counts: `Light: 3453\tRegular: 253\tTotal: 3706` of the `PLUGINS` section, else counted
/// from its lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCounts {
    pub total: u32,
    pub regular: u32,
    pub light: u32,
}

/// A register or stack slot with what Crash Logger says about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Slot {
    /// `RDI`, `RSP+60`.
    pub location: String,
    pub type_name: Option<String>,
    /// First quoted text of the slot line (`"Кролик"`, a `char*` string).
    pub text: Option<String>,
    pub form_id: Option<u32>,
    /// `("X.esp")` of the slot line.
    pub plugin: Option<String>,
    /// `void* -> Module+offset`: a pointer into a module.
    pub points_into: Option<(String, String)>,
    /// Detail lines below the slot: (indent depth, trimmed text).
    pub details: Vec<(usize, String)>,
}

/// One frame of a Papyrus stack trace (`[TMS_SFQ (FED0CD62)].TMS_X.F() - "TMS_X.psc" Line 12`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptFrame {
    /// Script name (`TMS_StageFlowController`).
    pub script: String,
    /// `TMS_StageFlowController.SetManualUpdate()`.
    pub call: String,
    pub line: Option<u32>,
    /// Form id of the object the script is attached to, when shown.
    pub form_id: Option<u32>,
    /// The slot the trace was found in.
    pub location: String,
}

/// The Papyrus virtual machine state Crash Logger prints with a `VirtualMachine*`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmState {
    pub overstressed: Option<bool>,
    pub running_stacks: Option<u32>,
    pub waiting_messages: Option<u32>,
    pub frozen: Option<bool>,
}

/// A loaded plugin of the `PLUGINS` section: its load-order slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedPlugin {
    /// `0x00..0xFD` for full plugins, `0xFE` for light ones.
    pub index: u8,
    /// Light plugin slot (`FE:D78` → `0xD78`).
    pub light: Option<u16>,
    pub name: String,
}

/// A whole parsed log.
#[derive(Debug, Clone, Default)]
pub struct CrashLog {
    pub format: LogFormat,
    /// `2026-11-13 22:12:29` as written by Crash Logger (local time).
    pub crash_time: Option<String>,
    /// `1.6.1170`.
    pub game_version: Option<String>,
    /// `1-27-0-0` (Crash Logger) or the NSF framework version.
    pub logger_version: Option<String>,
    /// `EXCEPTION_ACCESS_VIOLATION`, `C++ Exception`.
    pub exception: Option<String>,
    pub address: Option<String>,
    /// Module and offset of the exception address (none: outside every module).
    pub module: Option<String>,
    pub offset: Option<String>,
    /// Text after the module+offset of the exception line (instruction, function).
    pub detail: Option<String>,
    pub access: Option<AccessViolation>,
    pub objects: Vec<RelevantObject>,
    pub frames: Vec<Frame>,
    pub registers: Vec<Slot>,
    pub stack: Vec<Slot>,
    pub script_frames: Vec<ScriptFrame>,
    pub vm: Option<VmState>,
    pub modules: Vec<String>,
    /// (DLL, version).
    pub skse_plugins: Vec<(String, Option<String>)>,
    pub game_state: Vec<String>,
    pub plugins: Vec<LoadedPlugin>,
    /// `Process Uptime: 00:25:58`, in seconds.
    pub uptime_s: Option<u64>,
    /// `Likely Role:` of the crashing thread.
    pub thread_role: Option<String>,
    /// The `C++ EXCEPTION` section.
    pub cpp: Option<CppException>,
    /// The memory part of `SYSTEM SPECS`.
    pub specs: Option<SystemSpecs>,
    /// The counts line of `PLUGINS` (see [`plugin_counts`] for a log without it).
    pub plugin_counts: Option<PluginCounts>,
}

/// Plugin counts of a log: its counts line, else counted from the `PLUGINS` lines (`None`: no
/// plugin list at all, e.g. a truncated log).
pub fn plugin_counts(log: &CrashLog) -> Option<PluginCounts> {
    if let Some(c) = log.plugin_counts {
        return Some(c);
    }
    if log.plugins.is_empty() {
        return None;
    }
    let light = log.plugins.iter().filter(|p| p.light.is_some()).count() as u32;
    let total = log.plugins.len() as u32;
    Some(PluginCounts {
        total,
        regular: total - light,
        light,
    })
}

/// What a suspect is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SuspectKind {
    Dll,
    Plugin,
    Mesh,
    Script,
    Form,
    Mod,
}

/// A suspect before it is mapped to a mod.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSuspect {
    pub kind: SuspectKind,
    /// `ImprovedCameraSE.dll`, `Apprentice.esp`, `meshes\actors\...\x.nif`, `RaceMenu.pex`.
    pub name: String,
    /// 0..1.
    pub weight: f64,
    /// Russian: where in the log.
    pub evidence: String,
    /// Data-relative path whose VFS winner provides it (`SKSE\Plugins\X.dll`,
    /// `meshes\x.nif`, `scripts\X.pex`); plugins are looked up by name. `None` = cannot be
    /// mapped (a bare file name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookup: Option<String>,
}

/// The analysis of one log (what the app caches).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub format: LogFormat,
    pub crash_time: Option<String>,
    pub game_version: Option<String>,
    pub logger_version: Option<String>,
    pub signature: String,
    pub exception: Option<String>,
    pub probable_cause: Option<String>,
    pub suspects: Vec<RawSuspect>,
    /// Crash Logger's VM block says `Overstressed: true` with `Freeze State: kFrozen`: the
    /// crash came while Papyrus was overloaded during a save or a load (all three such logs of
    /// the owner's build, design note §1.7 A).
    #[serde(default)]
    pub papyrus_overload: bool,
}

// ----------------------------------------------------------------------------------- parse

/// Upper-case hex offset with at least 7 digits (Crash Logger's width).
pub fn norm_offset(hex: &str) -> String {
    let h = hex.trim().trim_start_matches("0x").trim_start_matches("0X");
    let h = h.to_ascii_uppercase();
    if h.len() >= 7 { h } else { format!("{h:0>7}") }
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// `Module.dll+0012AB` → (module, offset).
fn module_offset(tok: &str) -> Option<(String, String)> {
    let tok = tok
        .trim()
        .trim_matches(|c| c == '(' || c == ')' || c == ',');
    let (m, off) = tok.rsplit_once('+')?;
    let lower = m.to_ascii_lowercase();
    if !(lower.ends_with(".dll") || lower.ends_with(".exe")) || !is_hex(off) || m.is_empty() {
        return None;
    }
    Some((m.to_string(), norm_offset(off)))
}

fn parse_hex(s: &str) -> Option<u64> {
    let s = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    u64::from_str_radix(s, 16).ok()
}

/// Quoted strings of a line, with whether each was inside `(...)` (`("X.esp")`).
fn quoted(line: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let b: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '"' {
            let start = i + 1;
            let mut j = start;
            while j < b.len() && b[j] != '"' {
                j += 1;
            }
            if j >= b.len() {
                break;
            }
            let text: String = b[start..j].iter().collect();
            let paren = start >= 2 && b[start - 2] == '(';
            out.push((text, paren));
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// `[0x0006E296]` of a line.
fn form_id_of(line: &str) -> Option<u32> {
    let mut rest = line;
    while let Some(p) = rest.find("[0x") {
        let after = &rest[p + 3..];
        if let Some(end) = after.find(']') {
            let hex = &after[..end];
            if is_hex(hex) && hex.len() <= 8 {
                return u32::from_str_radix(hex, 16).ok();
            }
        }
        rest = &rest[p + 3..];
    }
    None
}

/// A plugin file name.
pub fn is_plugin_file(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    (l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")) && l.len() < 200
}

/// Files whose provider can be looked up.
pub(crate) fn is_asset_path(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [
        ".nif", ".hkx", ".tri", ".dds", ".bsa", ".pex", ".psc", ".swf", ".bgsm", ".bgem",
    ]
    .iter()
    .any(|e| l.ends_with(e))
}

/// The first `(...)` group of `s` (balanced), and the rest after it.
fn paren_group(s: &str) -> Option<(&str, &str)> {
    let start = s.find('(')?;
    let mut depth = 0usize;
    for (i, c) in s[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let end = start + i;
                    return Some((&s[start + 1..end], &s[end + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// Leading tabs (4 spaces count as one).
fn depth_of(raw: &str) -> usize {
    let mut d = 0;
    let mut spaces = 0;
    for c in raw.chars() {
        match c {
            '\t' => d += 1,
            ' ' => {
                spaces += 1;
                if spaces == 4 {
                    d += 1;
                    spaces = 0;
                }
            }
            _ => break,
        }
    }
    d
}

/// The section a header line starts (`None`: not a header). Headers start at column 0, are
/// upper case before any `(`, and end with `:`.
fn section_of(raw: &str) -> Option<&'static str> {
    if raw.starts_with([' ', '\t']) {
        return None;
    }
    let t = raw.trim_end();
    if !t.ends_with(':') || t.len() > 60 || !t.starts_with(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    if t == "C++ EXCEPTION:" {
        return Some("cpp");
    }
    let head = t.split(['(', ':']).next().unwrap_or("");
    if !head
        .chars()
        .all(|c| c.is_ascii_uppercase() || c == ' ' || c == '_')
    {
        return None;
    }
    let head = head.trim();
    Some(match head {
        "ACCESS VIOLATION ANALYSIS" => "av",
        "POSSIBLE RELEVANT OBJECTS" => "objects",
        "PROCESS INFO" => "process",
        "THREAD CONTEXT" => "thread",
        "SYSTEM SPECS" => "system",
        "CALL STACK" | "PROBABLE CALL STACK" => "stack-frames",
        "REGISTERS" => "registers",
        "STACK" => "stack",
        "MODULES" => "modules",
        "SKSE PLUGINS" => "skse",
        "GAME STATE" => "game",
        "PLUGINS" => "plugins",
        _ => "other",
    })
}

/// Parses a crash log of any supported format. Never fails: unknown text gives
/// `format: Unknown` with whatever could be read.
pub fn parse(text: &str) -> CrashLog {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head: String = text.lines().take(20).collect::<Vec<_>>().join("\n");
    if head.contains("Unhandled native exception occurred at")
        || head.contains("FrameworkName: NetScriptFramework")
    {
        return parse_nsf(text);
    }
    parse_crash_logger(text)
}

fn parse_crash_logger(text: &str) -> CrashLog {
    let mut log = CrashLog::default();
    let mut section = "head";
    let mut slot: Option<Slot> = None;
    let mut slot_section = "";
    let mut in_trace = false;

    let flush = |log: &mut CrashLog, slot: &mut Option<Slot>, which: &str| {
        if let Some(s) = slot.take() {
            if which == "registers" {
                log.registers.push(s);
            } else {
                log.stack.push(s);
            }
        }
    };

    for raw in text.lines() {
        let raw = raw.trim_end_matches('\r');
        if let Some(sec) = section_of(raw) {
            flush(&mut log, &mut slot, slot_section);
            section = sec;
            in_trace = false;
            continue;
        }
        let line = raw.trim();
        if line.is_empty() {
            in_trace = false;
            continue;
        }
        match section {
            "head" => head_line(&mut log, line),
            "av" => {
                let av = log.access.get_or_insert_with(AccessViolation::default);
                if let Some(rest) = line.strip_prefix("Base Register:") {
                    // `rcx = 0x0000000000000000 (likely invalid)`
                    let mut parts = rest.split('=');
                    av.base_register = parts.next().map(|r| r.trim().to_string());
                    av.base_value = parts
                        .next()
                        .and_then(|v| v.split_whitespace().next())
                        .and_then(parse_hex);
                }
            }
            "objects" => {
                if let Some(o) = object_line(line) {
                    log.objects.push(o);
                }
            }
            "process" => {
                if let Some(rest) = line.strip_prefix("Process Uptime:") {
                    log.uptime_s = uptime(rest);
                }
            }
            "thread" => {
                if let Some(rest) = line.strip_prefix("Likely Role:") {
                    log.thread_role = Some(rest.trim().to_string());
                }
            }
            "cpp" => cpp_line(log.cpp.get_or_insert_with(CppException::default), line),
            "system" => specs_line(log.specs.get_or_insert_with(SystemSpecs::default), line),
            "stack-frames" => {
                if let Some(f) = frame_line(line) {
                    log.frames.push(f);
                }
            }
            "registers" | "stack" => {
                let depth = depth_of(raw);
                let starts_slot = depth == 1
                    && (section == "stack" && line.starts_with("[RSP+")
                        || section == "registers"
                            && line
                                .split_whitespace()
                                .next()
                                .is_some_and(|r| r.len() <= 3 && r.starts_with('R')));
                if starts_slot {
                    flush(&mut log, &mut slot, slot_section);
                    slot = Some(slot_line(line, section));
                    slot_section = section;
                    in_trace = false;
                    continue;
                }
                let Some(s) = slot.as_mut() else { continue };
                if line == "Stack Trace:" {
                    in_trace = true;
                    continue;
                }
                if (in_trace || (depth == 0 && line.starts_with('[') && line.contains(".psc\"")))
                    && let Some(sf) = script_frame(line, &s.location)
                {
                    log.script_frames.push(sf);
                    continue;
                }
                // Papyrus VM details.
                if s.type_name
                    .as_deref()
                    .is_some_and(|t| t.contains("VirtualMachine"))
                {
                    let vm = log.vm.get_or_insert_with(VmState::default);
                    if let Some(v) = line.strip_prefix("Overstressed:") {
                        vm.overstressed = Some(v.trim().eq_ignore_ascii_case("true"));
                    } else if let Some(v) = line.strip_prefix("Running Stacks Count:") {
                        vm.running_stacks = v.trim().parse().ok();
                    } else if let Some(v) = line.strip_prefix("Waiting Function Messages:") {
                        vm.waiting_messages = v.trim().parse().ok();
                    } else if let Some(v) = line.strip_prefix("Freeze State:") {
                        vm.frozen = Some(v.trim() == "kFrozen");
                    }
                }
                if s.details.len() < 64 {
                    s.details.push((depth, line.to_string()));
                }
            }
            "modules" => {
                if let Some(name) = line.split_whitespace().next()
                    && (name.to_ascii_lowercase().ends_with(".dll")
                        || name.to_ascii_lowercase().ends_with(".exe"))
                {
                    // Names may contain spaces: the address is the last token.
                    let name = match line.rsplit_once(char::is_whitespace) {
                        Some((n, addr)) if addr.starts_with("0x") => n.trim(),
                        _ => line,
                    };
                    log.modules.push(name.to_string());
                }
            }
            "skse" => {
                // `AHZmoreHUDPlugin.dll v5.2.2` (names may contain spaces).
                let (name, ver) = match line.rsplit_once(" v") {
                    Some((n, v))
                        if n.to_ascii_lowercase().ends_with(".dll")
                            && v.starts_with(|c: char| c.is_ascii_digit()) =>
                    {
                        (n.trim().to_string(), Some(v.trim().to_string()))
                    }
                    _ => (line.to_string(), None),
                };
                log.skse_plugins.push((name, ver));
            }
            "game" => log.game_state.push(line.to_string()),
            "plugins" => {
                if let Some(p) = plugin_line(line) {
                    log.plugins.push(p);
                } else if let Some(c) = counts_line(line) {
                    log.plugin_counts = Some(c);
                }
            }
            _ => {}
        }
    }
    flush(&mut log, &mut slot, slot_section);
    if log.exception.is_some() || !log.frames.is_empty() {
        log.format = LogFormat::CrashLogger;
    }
    log
}

fn uptime(s: &str) -> Option<u64> {
    // `00:25:58 (1558777ms)` or `1d 02:03:04`
    let t = s.split_whitespace().find(|p| p.contains(':'))?;
    let n: Vec<u64> = t.split(':').filter_map(|p| p.parse().ok()).collect();
    match n.as_slice() {
        [h, m, s] => Some(h * 3600 + m * 60 + s),
        [m, s] => Some(m * 60 + s),
        _ => None,
    }
}

/// `Type: (std::system_error*)`, `Info: …`, `Throw Location: JContainers64.dll+018BF04`.
fn cpp_line(c: &mut CppException, line: &str) {
    if let Some(v) = line.strip_prefix("Type:") {
        let v = v.trim();
        let v = paren_group(v).map_or(v, |(inner, _)| inner).trim();
        let v = v.trim_end_matches('*').trim();
        if !v.is_empty() {
            c.type_name = Some(v.to_string());
        }
    } else if let Some(v) = line.strip_prefix("Info:") {
        let v: String = v.trim().chars().take(400).collect();
        if !v.is_empty() {
            c.info = Some(v);
        }
    } else if let Some(v) = line.strip_prefix("Throw Location:") {
        match v.split_whitespace().find_map(module_offset) {
            Some((m, off)) => {
                c.thrower = Some(m);
                c.thrower_offset = Some(off);
            }
            None => {
                let v = v.trim();
                if !v.is_empty() && !v.contains(' ') {
                    c.thrower = Some(v.to_string());
                }
            }
        }
    }
}

/// `22.39 GB/31.15 GB`, `8.31/14.87 GB` → (used, total) in GB.
fn used_total_gb(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.split_once('/')?;
    let num = |p: &str| -> Option<f64> {
        let t = p.trim();
        let n: String = t
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
            .collect();
        let v: f64 = n.replace(',', ".").parse().ok()?;
        let unit = t[n.len()..].trim().to_ascii_uppercase();
        Some(if unit.starts_with("MB") {
            v / 1024.0
        } else if unit.starts_with("TB") {
            v * 1024.0
        } else {
            v
        })
    };
    Some((num(a)?, num(b)?))
}

/// The memory lines of `SYSTEM SPECS`.
fn specs_line(s: &mut SystemSpecs, line: &str) {
    if let Some(v) = line.strip_prefix("PHYSICAL MEMORY:") {
        if let Some((u, t)) = used_total_gb(v) {
            s.ram_used_gb = Some(u);
            s.ram_total_gb = Some(t);
        }
    } else if let Some(v) = line.strip_prefix("GPU MEMORY:") {
        if let Some((u, t)) = used_total_gb(v) {
            s.vram_used_gb = Some(u);
            s.vram_total_gb = Some(t);
        }
    } else if let Some(v) = line.strip_prefix("PROCESS MEMORY:") {
        if let Some((_, rest)) = v.split_once("Private:") {
            let n: String = rest
                .trim()
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            s.private_mb = n.parse().ok();
        }
    } else if let Some(rest) = line.strip_prefix("GPU #")
        && let Some((_, name)) = rest.split_once(':')
        && s.gpus.len() < 8
    {
        let name = name.trim();
        if !name.is_empty() {
            s.gpus.push(name.to_string());
        }
    }
}

/// `Light: 3453\tRegular: 253\tTotal: 3706`.
fn counts_line(line: &str) -> Option<PluginCounts> {
    let get = |key: &str| -> Option<u32> {
        let (_, rest) = line.split_once(key)?;
        rest.trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    };
    let total = get("Total:")?;
    Some(PluginCounts {
        total,
        regular: get("Regular:").unwrap_or(0),
        light: get("Light:").unwrap_or(0),
    })
}

/// `-> 18978+0x5A` of a frame detail → (ID, offset in the function). Crash Logger prints it
/// right after the address (`-> 18978+0x5A\tmov …`) or after the function name
/// (`cmp … |  hkbStateMachine::sub_140A19750_ADB41B -> 59380+0xFB\tcmp …`).
pub(crate) fn al_ref(detail: &str) -> Option<(u32, Option<u32>)> {
    detail.match_indices("->").find_map(|(i, _)| {
        let tok = detail[i + 2..].split_whitespace().next()?;
        let (id, off) = match tok.split_once('+') {
            Some((id, off)) => (id, Some(off)),
            None => (tok, None),
        };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let id: u32 = id.parse().ok()?;
        let off = match off {
            Some(o) => {
                let h = o.strip_prefix("0x").or_else(|| o.strip_prefix("0X"))?;
                Some(u32::from_str_radix(h, 16).ok()?)
            }
            None => None,
        };
        Some((id, off))
    })
}

fn head_line(log: &mut CrashLog, line: &str) {
    if let Some(t) = line.strip_prefix("CRASH TIME:") {
        log.crash_time = Some(t.trim().to_string());
    } else if let Some(v) = line
        .strip_prefix("Skyrim SSE v")
        .or_else(|| line.strip_prefix("Skyrim AE v"))
        .or_else(|| line.strip_prefix("Skyrim VR v"))
        .or_else(|| line.strip_prefix("Skyrim Special Edition v"))
    {
        log.game_version = v.split_whitespace().next().map(str::to_string);
    } else if line.starts_with("CrashLogger") || line.starts_with("Crash Logger") {
        // `CrashLoggerSSE v1-27-0-0 Oct 25 2026 06:20:14`
        log.logger_version = line
            .split_whitespace()
            .find(|t| t.starts_with('v') && t[1..].starts_with(|c: char| c.is_ascii_digit()))
            .map(|t| t[1..].to_string());
    } else if let Some(rest) = line.strip_prefix("Unhandled exception") {
        exception_line(log, rest);
    } else if let Some(rest) = line.strip_prefix("Access Violation: Tried to") {
        // `read memory at 0x...`
        let av = log.access.get_or_insert_with(AccessViolation::default);
        let mut it = rest.split_whitespace();
        av.kind = it.next().map(str::to_string);
        av.address = rest.split_whitespace().last().map(str::to_string);
    }
}

/// ` "EXCEPTION_ACCESS_VIOLATION" at 0x7FF6F9FE789A SkyrimSE.exe+02B789A\tmov rcx, [rcx+0x130]`
fn exception_line(log: &mut CrashLog, rest: &str) {
    let q = quoted(rest);
    log.exception = q.first().map(|(t, _)| t.clone());
    let after = rest.rsplit_once('"').map_or(rest, |(_, a)| a).trim_start();
    let after = after.strip_prefix("at").unwrap_or(after).trim_start();
    let mut toks = after.split_whitespace();
    log.address = toks.next().map(str::to_string);
    if let Some(t) = toks.next()
        && let Some((m, off)) = module_offset(t)
    {
        log.module = Some(m);
        log.offset = Some(off);
        let pos = after.find(t).map(|p| p + t.len()).unwrap_or(after.len());
        let d = after[pos..].trim();
        if !d.is_empty() {
            log.detail = Some(d.to_string());
        }
    }
}

/// `RDI: (Character*) "Кролик" [0x0006E296] ("Skyrim.esm")`
fn object_line(line: &str) -> Option<RelevantObject> {
    let (loc, rest) = line.split_once(':')?;
    let loc = loc.trim();
    if loc.is_empty() || loc.contains(' ') {
        return None;
    }
    let (ty, after) = paren_group(rest)?;
    // `FormID 0x14 -> PlayerCharacter* 0x3025E898100`: the type is the middle part.
    let type_name = match ty.split_once("->") {
        Some((_, t)) => t.split_whitespace().next().unwrap_or(t).trim().to_string(),
        None => ty.trim().to_string(),
    };
    let mut o = RelevantObject {
        location: loc.to_string(),
        type_name,
        form_id: form_id_of(after),
        ..RelevantObject::default()
    };
    for (text, paren) in quoted(after) {
        if paren {
            if is_plugin_file(&text) {
                o.plugin.get_or_insert(text);
            } else if is_asset_path(&text) {
                o.path.get_or_insert(text);
            }
        } else if o.name.is_none() {
            o.name = Some(text);
        }
    }
    Some(o)
}

/// `[ 0][P] 0x7FF6F9FE789A   SkyrimSE.exe+02B789A -> 18978+0x5A\tmov rcx, [rcx+0x130]` and the
/// older `[ 0] 0x7FF6... SkyrimSE.exe+0C35E36 -> 68854+0x116`.
fn frame_line(line: &str) -> Option<Frame> {
    let rest = line.strip_prefix('[')?;
    let (idx, rest) = rest.split_once(']')?;
    let index = idx.trim().parse().ok()?;
    let (probable, rest) = if let Some(r) = rest.strip_prefix("[P]") {
        (true, r)
    } else if let Some(r) = rest.strip_prefix("[S]") {
        (false, r)
    } else {
        (true, rest)
    };
    let mut toks = rest.split_whitespace();
    let _addr = toks.next()?;
    let mut f = Frame {
        index,
        probable,
        ..Frame::default()
    };
    if let Some(t) = toks.next()
        && let Some((m, off)) = module_offset(t)
    {
        f.module = Some(m);
        f.offset = Some(off);
        let pos = rest.find(t).map(|p| p + t.len()).unwrap_or(rest.len());
        f.detail = rest[pos..].trim().to_string();
        if let Some((id, off)) = al_ref(&f.detail) {
            f.al_id = Some(id);
            f.al_off = off;
        }
    }
    Some(f)
}

/// A register (`RDI 0x25CC8969600 (Character*) "Кролик" [0x0006E296] ("Skyrim.esm")`) or
/// stack slot (`[RSP+60 ] 0x25DC8A24280 (BSFadeNode*) "skeleton.nif"`).
fn slot_line(line: &str, section: &str) -> Slot {
    let (location, rest) = if section == "stack" {
        let inner = line.trim_start_matches('[');
        match inner.split_once(']') {
            Some((l, r)) => (l.trim().to_string(), r),
            None => (inner.to_string(), ""),
        }
    } else {
        match line.split_once(char::is_whitespace) {
            Some((r, rest)) => (r.to_string(), rest),
            None => (line.to_string(), ""),
        }
    };
    let mut s = Slot {
        location,
        ..Slot::default()
    };
    if let Some((ty, after)) = paren_group(rest) {
        let ty = ty.trim();
        if let Some(target) = ty.strip_prefix("void* ->") {
            if let Some(t) = target.split_whitespace().next() {
                s.points_into = module_offset(t);
            }
            s.type_name = Some("void*".into());
        } else {
            s.type_name = Some(ty.to_string());
        }
        s.form_id = form_id_of(after);
        for (text, paren) in quoted(after) {
            if paren && is_plugin_file(&text) {
                s.plugin.get_or_insert(text);
            } else if !paren && s.text.is_none() {
                s.text = Some(text);
            }
        }
    }
    s
}

/// `[TMS_SFQ (FED0CD62)].TMS_StageFlowController.SetManualUpdate() - "TMS_StageFlowController.psc" Line 1288`
fn script_frame(line: &str, location: &str) -> Option<ScriptFrame> {
    let q = quoted(line);
    let file = q
        .iter()
        .find(|(t, _)| t.to_ascii_lowercase().ends_with(".psc"))?;
    let script = file.0[..file.0.len() - 4].to_string();
    let call = line
        .split_once("].")
        .map(|(_, r)| r)
        .unwrap_or(line)
        .split(" - ")
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let form_id = line
        .split_once('(')
        .and_then(|(_, r)| r.split_once(')'))
        .and_then(|(h, _)| {
            if is_hex(h) {
                u32::from_str_radix(h, 16).ok()
            } else {
                None
            }
        });
    let line_no = line
        .rsplit_once("Line ")
        .and_then(|(_, n)| n.trim().parse().ok());
    Some(ScriptFrame {
        script,
        call,
        line: line_no,
        form_id,
        location: location.to_string(),
    })
}

/// `[ 0]     Skyrim.esm`, `[FE:D78] Boots Calves Fix.esp`.
fn plugin_line(line: &str) -> Option<LoadedPlugin> {
    let rest = line.strip_prefix('[')?;
    let (idx, name) = rest.split_once(']')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let idx = idx.trim();
    let (index, light) = match idx.split_once(':') {
        Some((a, b)) => (
            u8::from_str_radix(a.trim(), 16).ok()?,
            Some(u16::from_str_radix(b.trim(), 16).ok()?),
        ),
        None => (u8::from_str_radix(idx, 16).ok()?, None),
    };
    Some(LoadedPlugin {
        index,
        light,
        name: name.to_string(),
    })
}

// --------------------------------------------------------------------------------- NSF

/// .NET Script Framework: `Unhandled native exception occurred at 0x... (SkyrimSE.exe+C53E05)
/// on thread N!`, brace-delimited sections.
fn parse_nsf(text: &str) -> CrashLog {
    let mut log = CrashLog {
        format: LogFormat::NetScriptFramework,
        exception: Some("EXCEPTION_ACCESS_VIOLATION".into()),
        ..CrashLog::default()
    };
    let mut section = String::new();
    let mut in_block = false;
    let mut last_header = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line == "{" {
            in_block = true;
            section = last_header.to_ascii_lowercase();
            continue;
        }
        if line == "}" {
            in_block = false;
            section.clear();
            continue;
        }
        if !in_block {
            last_header = line.to_string();
            if let Some(rest) = line.strip_prefix("Unhandled native exception occurred at") {
                let mut toks = rest.split_whitespace();
                log.address = toks.next().map(str::to_string);
                if let Some(t) = toks.next()
                    && let Some((m, off)) = module_offset(t)
                {
                    log.module = Some(m);
                    log.offset = Some(off);
                }
            } else if let Some(v) = line.strip_prefix("ApplicationVersion:") {
                let v = v.trim();
                log.game_version = Some(v.strip_suffix(".0").unwrap_or(v).to_string());
            } else if let Some(v) = line.strip_prefix("FrameworkVersion:") {
                log.logger_version = Some(format!("NSF {}", v.trim()));
            } else if let Some(v) = line.strip_prefix("Time:") {
                log.crash_time = Some(v.trim().to_string());
            }
            continue;
        }
        if section.starts_with("probable callstack") {
            // `[0]   0x7FF7A9D53E05     (SkyrimSE.exe+C53E05)          BSGeometry::unk+15`
            let Some(rest) = line.strip_prefix('[') else {
                continue;
            };
            let Some((idx, rest)) = rest.split_once(']') else {
                continue;
            };
            let mut f = Frame {
                index: idx.trim().parse().unwrap_or(log.frames.len() as u32),
                probable: true,
                ..Frame::default()
            };
            if let Some((inner, after)) = paren_group(rest)
                && let Some((m, off)) = module_offset(inner)
            {
                f.module = Some(m);
                f.offset = Some(off);
                f.detail = after.trim().to_string();
            }
            log.frames.push(f);
        } else if section.starts_with("possible relevant objects") {
            // `[   0] Character(FormId: 00000014, File: `Skyrim.esm`, BaseForm: ...)`
            let Some(rest) = line.strip_prefix('[') else {
                continue;
            };
            let Some((loc, rest)) = rest.split_once(']') else {
                continue;
            };
            let rest = rest.trim();
            let type_name = rest.split('(').next().unwrap_or(rest).trim().to_string();
            let ticked: Vec<&str> = rest.split('`').skip(1).step_by(2).collect();
            let mut o = RelevantObject {
                location: format!("SP+{}", loc.trim()),
                type_name,
                ..RelevantObject::default()
            };
            for t in ticked {
                if is_plugin_file(t) {
                    if o.plugin.is_some() {
                        o.related.push(t.to_string());
                    }
                    o.plugin.get_or_insert(t.to_string());
                } else if is_asset_path(t) {
                    o.path.get_or_insert(t.to_string());
                } else if o.name.is_none() {
                    o.name = Some(t.to_string());
                }
            }
            if let Some(p) = rest.find("FormId:") {
                let hex: String = rest[p + 7..]
                    .trim_start()
                    .chars()
                    .take_while(char::is_ascii_hexdigit)
                    .collect();
                o.form_id = u32::from_str_radix(&hex, 16).ok();
            }
            log.objects.push(o);
        } else if section.starts_with("modules") {
            if let Some((name, _)) = line.split_once(':') {
                log.modules.push(name.trim().to_string());
            }
        } else if section.starts_with("plugins") && is_plugin_file(line) {
            log.plugins.push(LoadedPlugin {
                index: 0,
                light: None,
                name: line.to_string(),
            });
        }
    }
    log
}

// ------------------------------------------------------------------------------ analysis

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// A Windows / runtime / API / overlay module.
pub fn is_system_module(m: &str) -> bool {
    let l = lower(m);
    SYSTEM_MODULES.contains(&l.as_str()) || l.starts_with("api-ms-win")
}

/// A graphics driver module.
pub fn is_driver_module(m: &str) -> bool {
    let l = lower(m);
    DRIVER_PREFIXES.iter().any(|p| l.starts_with(p))
}

/// The game executable.
pub fn is_game_module(m: &str) -> bool {
    matches!(
        lower(m).as_str(),
        "skyrimse.exe" | "skyrimvr.exe" | "skyrim.exe"
    )
}

/// SKSE's own runtime DLL (`skse64_1_6_1170.dll`).
pub fn is_skse_runtime(m: &str) -> bool {
    let l = lower(m);
    l.starts_with("skse64_") || l.starts_with("sksevr_")
}

/// A module a mod may have provided (not the game, not Windows, not a driver).
pub fn is_mod_module(m: &str) -> bool {
    !is_game_module(m) && !is_system_module(m) && !is_driver_module(m)
}

/// A base game master.
pub fn is_base_plugin(name: &str) -> bool {
    BASE_PLUGINS.contains(&lower(name).as_str())
}

/// The crash signature (see the module docs).
pub fn signature(log: &CrashLog) -> String {
    if let (Some(m), Some(off)) = (&log.module, &log.offset) {
        return format!("{m}+{off}");
    }
    let first = log.frames.iter().find(|f| f.module.is_some()).map(|f| {
        format!(
            "{}+{}",
            f.module.as_deref().unwrap_or(""),
            f.offset.as_deref().unwrap_or("")
        )
    });
    match (first, log.format) {
        (Some(f), _) => format!("(вне модулей) ← {f}"),
        (None, LogFormat::Unknown) => "(не разобран)".into(),
        (None, _) => "(вне модулей)".into(),
    }
}

/// Where a piece of evidence was found (its kind, for the merge rule).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ev {
    /// The crashing module.
    Crash,
    /// A frame of the probable call stack.
    Probable,
    /// A frame found only by the stack scan.
    Scan,
    /// A relevant object (its plugin, the plugins editing it, its file).
    Object,
    /// A register.
    Register,
    /// A stack slot.
    Stack,
    /// A Papyrus stack trace.
    Script,
}

impl Ev {
    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// Weight limit of a suspect seen only in objects, registers, the stack or scripts (not in the
/// crashing module or the probable call stack).
const WEAK_CAP: f64 = 0.5;
/// Bonus per further *kind* of evidence (repeats of one kind add nothing).
const KIND_BONUS: f64 = 0.1;

/// Builds the suspects and merges evidence for the same thing: the strongest piece counts, plus
/// [`KIND_BONUS`] for each further kind of evidence; a suspect without crash-module or
/// probable-stack evidence stays at or below [`WEAK_CAP`].
struct Suspects {
    list: Vec<RawSuspect>,
    /// Number of pieces of evidence per suspect (for «и ещё N»).
    hits: Vec<usize>,
    /// Kinds of evidence per suspect ([`Ev::bit`]).
    kinds: Vec<u8>,
}

impl Suspects {
    fn add(
        &mut self,
        ev: Ev,
        kind: SuspectKind,
        name: &str,
        weight: f64,
        evidence: String,
        lookup: Option<String>,
    ) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(i) = self
            .list
            .iter()
            .position(|s| s.kind == kind && s.name.eq_ignore_ascii_case(name))
        {
            let s = &mut self.list[i];
            s.weight = s.weight.max(weight);
            self.kinds[i] |= ev.bit();
            self.hits[i] += 1;
            if self.hits[i] <= 2 {
                s.evidence.push_str("; ");
                s.evidence.push_str(&evidence);
            }
            if s.lookup.is_none() {
                s.lookup = lookup;
            }
            return;
        }
        self.list.push(RawSuspect {
            kind,
            name: name.to_string(),
            weight: weight.clamp(0.0, 0.95),
            evidence,
            lookup,
        });
        self.hits.push(1);
        self.kinds.push(ev.bit());
    }

    fn finish(mut self) -> Vec<RawSuspect> {
        let strong = Ev::Crash.bit() | Ev::Probable.bit();
        for ((s, n), k) in self.list.iter_mut().zip(&self.hits).zip(&self.kinds) {
            if *n > 2 {
                s.evidence.push_str(&format!(" и ещё {}", n - 2));
            }
            let extra = f64::from(k.count_ones().saturating_sub(1));
            let mut w = (s.weight + KIND_BONUS * extra).min(0.95);
            if k & strong == 0 {
                w = w.min(WEAK_CAP);
            }
            s.weight = (w * 100.0).round() / 100.0;
        }
        self.list.sort_by(|a, b| {
            b.weight
                .partial_cmp(&a.weight)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.list.truncate(30);
        self.list
    }
}

/// The plugin a form id belongs to, from the `PLUGINS` section.
pub fn plugin_of_form(log: &CrashLog, form_id: u32) -> Option<&str> {
    let top = (form_id >> 24) as u8;
    match top {
        0xFF => None,
        0xFE => {
            let light = ((form_id >> 12) & 0xFFF) as u16;
            log.plugins
                .iter()
                .find(|p| p.index == 0xFE && p.light == Some(light))
                .map(|p| p.name.as_str())
        }
        i => log
            .plugins
            .iter()
            .find(|p| p.index == i && p.light.is_none())
            .map(|p| p.name.as_str()),
    }
}

/// Data-relative path of a mesh / asset path as Crash Logger prints it
/// (`data\MESHES\armor\x.nif`, `dyndolod\lod\x.nif` relative to `meshes`).
pub fn asset_lookup(path: &str) -> Option<String> {
    let p = path.trim().replace('/', "\\");
    let l = lower(&p);
    let l = l.strip_prefix(".\\").unwrap_or(&l).to_string();
    let rel = if let Some(r) = l.strip_prefix("data\\") {
        r.to_string()
    } else {
        l
    };
    if !rel.contains('\\') {
        return None; // a bare file name: no folder to look it up in
    }
    let top = rel.split('\\').next().unwrap_or("");
    let known = [
        "meshes",
        "textures",
        "scripts",
        "sound",
        "interface",
        "skse",
        "seq",
        "music",
        "materials",
        "shadersfx",
        "lodsettings",
        "grass",
        "strings",
    ];
    Some(if known.contains(&top) {
        rel
    } else if rel.ends_with(".nif") || rel.ends_with(".tri") || rel.ends_with(".hkx") {
        format!("meshes\\{rel}")
    } else if rel.ends_with(".dds") {
        format!("textures\\{rel}")
    } else {
        rel
    })
}

/// The register / stack slot at `location` (`RDI`, `RSP+60`).
pub(crate) fn slot_at<'a>(log: &'a CrashLog, location: &str) -> Option<&'a Slot> {
    let key = location.replace(' ', "");
    log.registers
        .iter()
        .chain(log.stack.iter())
        .find(|s| s.location.replace(' ', "").eq_ignore_ascii_case(&key))
}

/// `Modified by: A -> B -> C` of a slot at its shallowest depth.
pub(crate) fn modified_by(slot: &Slot) -> Vec<String> {
    let mut best: Option<(usize, &str)> = None;
    for (d, t) in &slot.details {
        if let Some(rest) = t.strip_prefix("Modified by:")
            && best.is_none_or(|(bd, _)| *d < bd)
        {
            best = Some((*d, rest));
        }
    }
    best.map(|(_, r)| {
        r.split("->")
            .map(|p| p.trim().trim_end_matches('.').to_string())
            .filter(|p| is_plugin_file(p))
            .collect()
    })
    .unwrap_or_default()
}

/// Asset paths named in a slot (its line and details).
pub(crate) fn slot_paths(slot: &Slot) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(t) = &slot.text
        && is_asset_path(t)
    {
        out.push(t.clone());
    }
    for (_, d) in &slot.details {
        for (t, _) in quoted(d) {
            if is_asset_path(&t) && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&t)) {
                out.push(t);
            }
        }
    }
    out
}

/// Short object description: `«Кролик» (Character)`.
fn object_text(o: &RelevantObject) -> String {
    let ty = o.type_name.trim_end_matches('*');
    match &o.name {
        Some(n) => format!("«{n}» ({ty})"),
        None => ty.to_string(),
    }
}

/// Suspects of a parsed log (strongest first). See the module docs for the weights.
pub fn suspects(log: &CrashLog) -> Vec<RawSuspect> {
    let mut s = Suspects {
        list: Vec::new(),
        hits: Vec::new(),
        kinds: Vec::new(),
    };
    let dll_lookup = |m: &str| Some(format!("SKSE\\Plugins\\{m}"));
    let allocator = log
        .detail
        .as_deref()
        .is_some_and(|d| d.contains("tbbmalloc") || d.contains("scalable_"));

    // 1. The crashing module.
    if let Some(m) = &log.module
        && is_mod_module(m)
    {
        let (w, why) = if is_skse_runtime(m) {
            (
                0.5,
                format!(
                    "вылет произошёл внутри {m} (SKSE): обычно SKSE лишь выполняет работу других модов"
                ),
            )
        } else if allocator {
            (
                0.45,
                format!("вылет в распределителе памяти {m}: часто память испортил другой мод"),
            )
        } else if lower(&log.exception.clone().unwrap_or_default()).contains("c++") {
            (0.6, format!("исключение C++ выброшено в {m}"))
        } else {
            (0.9, format!("вылет произошёл внутри {m}"))
        };
        s.add(Ev::Crash, SuspectKind::Dll, m, w, why, dll_lookup(m));
    }
    // 2. Mod DLLs of the call stack.
    let crash_mod = log.module.as_deref().map(lower);
    // Each module counts once: consecutive frames of one DLL are one piece of evidence, and
    // the crashing module is already counted above.
    let mut seen: Vec<String> = crash_mod.iter().cloned().collect();
    for f in &log.frames {
        let Some(m) = &f.module else { continue };
        if !is_mod_module(m) {
            continue;
        }
        let lm = lower(m);
        if seen.contains(&lm) {
            continue;
        }
        seen.push(lm);
        if f.probable {
            let base = if is_skse_runtime(m) { 0.45 } else { 0.85 };
            let w = (base - 0.05 * f64::from(f.index)).clamp(0.25, base);
            s.add(
                Ev::Probable,
                SuspectKind::Dll,
                m,
                w,
                format!("в вероятном стеке вызовов, строка {}", f.index),
                dll_lookup(m),
            );
        } else {
            s.add(
                Ev::Scan,
                SuspectKind::Dll,
                m,
                0.12,
                format!(
                    "найден при просмотре стека, строка {} (слабая улика)",
                    f.index
                ),
                dll_lookup(m),
            );
        }
    }
    // 3. Relevant objects: plugins, the plugins that edit them last, meshes.
    for (i, o) in log.objects.iter().enumerate() {
        let in_register = !o.location.starts_with("RSP") && !o.location.starts_with("SP+");
        let base = if in_register {
            0.5
        } else if i < 6 {
            0.35
        } else {
            0.25
        };
        let what = object_text(o);
        let plugin = o.plugin.clone().or_else(|| {
            o.form_id
                .and_then(|id| plugin_of_form(log, id))
                .map(str::to_string)
        });
        if let Some(p) = &plugin
            && !is_base_plugin(p)
        {
            let w = if lower(p).starts_with("cc") {
                base * 0.4
            } else {
                base
            };
            s.add(
                Ev::Object,
                SuspectKind::Plugin,
                p,
                w,
                format!("объект {what} ({}) из этого плагина", o.location),
                None,
            );
        }
        for p in &o.related {
            if !is_base_plugin(p) && plugin.as_deref().is_none_or(|x| !x.eq_ignore_ascii_case(p)) {
                s.add(
                    Ev::Object,
                    SuspectKind::Plugin,
                    p,
                    base * 0.6,
                    format!("связанный объект {what} ({}) из этого плагина", o.location),
                    None,
                );
            }
        }
        if let Some(slot) = slot_at(log, &o.location) {
            let chain = modified_by(slot);
            let n = chain.len();
            for (k, p) in chain.iter().enumerate() {
                if is_base_plugin(p) || plugin.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(p))
                {
                    continue;
                }
                let (w, why) = if k + 1 == n {
                    (
                        base * 0.6,
                        format!("последняя правка объекта {what} ({})", o.location),
                    )
                } else {
                    (base * 0.3, format!("правит объект {what} ({})", o.location))
                };
                s.add(Ev::Object, SuspectKind::Plugin, p, w, why, None);
            }
            for path in slot_paths(slot) {
                if let Some(l) = asset_lookup(&path) {
                    s.add(
                        Ev::Object,
                        kind_of_asset(&l),
                        &l,
                        base * 0.8,
                        format!("файл объекта {what} ({})", o.location),
                        Some(l.clone()),
                    );
                }
            }
        }
        if let Some(path) = &o.path {
            match asset_lookup(path) {
                Some(l) => s.add(
                    Ev::Object,
                    kind_of_asset(&l),
                    &l,
                    base,
                    format!("файл объекта {what} ({})", o.location),
                    Some(l.clone()),
                ),
                None => s.add(
                    Ev::Object,
                    kind_of_asset(path),
                    path,
                    0.1,
                    format!("файл объекта {what} ({}), папка не указана", o.location),
                    None,
                ),
            }
        } else if let Some(n) = &o.name
            && is_asset_path(n)
            && o.location.len() <= 3
        {
            s.add(
                Ev::Object,
                kind_of_asset(n),
                n,
                0.1,
                format!(
                    "объект {} в регистре {}, папка не указана",
                    o.type_name.trim_end_matches('*'),
                    o.location
                ),
                None,
            );
        }
    }
    // 4. Meshes and other files named in registers and the stack (strings, loader streams).
    for (k, slot) in log.registers.iter().chain(log.stack.iter()).enumerate() {
        let w = if k < log.registers.len() { 0.3 } else { 0.2 };
        for path in slot_paths(slot) {
            if let Some(l) = asset_lookup(&path) {
                s.add(
                    if k < log.registers.len() {
                        Ev::Register
                    } else {
                        Ev::Stack
                    },
                    kind_of_asset(&l),
                    &l,
                    w,
                    format!("путь к файлу в {} ", slot.location)
                        .trim_end()
                        .to_string(),
                    Some(l.clone()),
                );
            }
        }
        // Plugins of forms in registers that are not relevant objects.
        if k < log.registers.len()
            && let Some(p) = &slot.plugin
            && !is_base_plugin(p)
            && !log
                .objects
                .iter()
                .any(|o| o.location.eq_ignore_ascii_case(&slot.location))
        {
            s.add(
                Ev::Register,
                SuspectKind::Plugin,
                p,
                0.3,
                format!("объект в регистре {}", slot.location),
                None,
            );
        }
    }
    // 5. Papyrus stack traces: the scripts that were running.
    for (i, sf) in log.script_frames.iter().enumerate() {
        let w = if i == 0 { 0.35 } else { 0.2 };
        let mut why = format!("скрипт в стеке Papyrus: {}", sf.call);
        if let Some(l) = sf.line {
            why.push_str(&format!(", строка {l}"));
        }
        let name = format!("{}.pex", sf.script);
        s.add(
            Ev::Script,
            SuspectKind::Script,
            &name,
            w,
            why,
            Some(format!("scripts\\{}.pex", sf.script)),
        );
        if let Some(p) = sf.form_id.and_then(|id| plugin_of_form(log, id))
            && !is_base_plugin(p)
        {
            s.add(
                Ev::Script,
                SuspectKind::Plugin,
                p,
                w * 0.6,
                format!("в нём объект со скриптом {}", sf.script),
                None,
            );
        }
    }
    let mut out = s.finish();
    let sym = crash_symbol(log);
    let module = log.module.clone().unwrap_or_default();
    if is_game_module(&module) && MESH_WORDS.iter().any(|w| sym.contains(w)) {
        // The mesh loader crashed and the log names a mesh: the cause names it too.
        if let Some(m) = out
            .iter_mut()
            .find(|x| x.kind == SuspectKind::Mesh && x.name.ends_with(".nif"))
        {
            m.weight = m.weight.max(0.7);
            m.evidence = format!(
                "вылет в загрузчике мешей, этот меш назван в журнале; {}",
                m.evidence
            );
        }
    }
    if sym.contains("tbbmalloc") || sym.contains("scalable_") {
        // Memory damaged earlier: nothing in this log is more than a weak clue.
        for x in &mut out {
            x.weight = x.weight.min(0.3);
            x.evidence.push_str(
                " — слабая улика: память повреждена раньше, виновник по журналу не виден",
            );
        }
    }
    out.sort_by(|a, b| {
        b.weight
            .partial_cmp(&a.weight)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

fn kind_of_asset(path: &str) -> SuspectKind {
    let l = lower(path);
    if l.ends_with(".pex") || l.ends_with(".psc") {
        SuspectKind::Script
    } else {
        SuspectKind::Mesh
    }
}

fn has_object(log: &CrashLog, needles: &[&str]) -> bool {
    log.objects
        .iter()
        .map(|o| o.type_name.as_str())
        .chain(
            log.registers
                .iter()
                .chain(log.stack.iter())
                .filter_map(|s| s.type_name.as_deref()),
        )
        .any(|t| needles.iter().any(|n| t.contains(n)))
}

/// Game functions of the mesh loader / renderer (rule R3).
pub(crate) const MESH_WORDS: [&str; 7] = [
    "NiSkinPartition",
    "BSTriShape",
    "BSGeometry",
    "BSDismemberSkinInstance",
    "NiSkinInstance",
    "BSSubIndexTriShape",
    "NiStream",
];

/// Text after `|` of the exception detail or the first probable frame: the function name.
pub(crate) fn crash_symbol(log: &CrashLog) -> String {
    let mut s = String::new();
    if let Some(d) = &log.detail {
        s.push_str(d);
    }
    if let Some(f) = log.frames.iter().find(|f| f.probable) {
        s.push(' ');
        s.push_str(&f.detail);
    }
    s
}

/// The first mod DLL in the probable call stack (not the SKSE runtime).
fn first_mod_frame(log: &CrashLog) -> Option<&str> {
    log.frames
        .iter()
        .filter(|f| f.probable)
        .filter_map(|f| f.module.as_deref())
        .find(|m| is_mod_module(m) && !is_skse_runtime(m))
}

/// The Russian name of an exception kind.
fn exception_text(e: &str) -> String {
    match e {
        "EXCEPTION_ACCESS_VIOLATION" => "ошибка доступа к памяти".into(),
        "EXCEPTION_STACK_OVERFLOW" => "переполнение стека".into(),
        "EXCEPTION_ILLEGAL_INSTRUCTION" => "недопустимая инструкция процессора".into(),
        "EXCEPTION_INT_DIVIDE_BY_ZERO" => "деление на ноль".into(),
        "EXCEPTION_BREAKPOINT" => "точка останова".into(),
        "EXCEPTION_PRIV_INSTRUCTION" => "привилегированная инструкция".into(),
        "EXCEPTION_IN_PAGE_ERROR" => "ошибка чтения страницы памяти с диска".into(),
        e if e.contains("C++") || e.contains("0xE06D7363") => "исключение C++".into(),
        other => format!("сбой {other}"),
    }
}

/// Short Russian probable cause from a table of rules (first match wins). Each rule checks
/// something the log really shows; without a match the text says the cause is unknown.
pub fn probable_cause(log: &CrashLog) -> Option<String> {
    if log.format == LogFormat::Unknown {
        return None;
    }
    let exc = log.exception.clone().unwrap_or_default();
    let module = log.module.clone().unwrap_or_default();
    let sym = crash_symbol(log);
    let save_markers = [
        "SaveStorageWrapper",
        "BGSSaveLoadManager",
        "SaveFileHandleReaderWriter",
        "saveload::Request",
    ];

    // R1. SKSE writing the co-save while saving.
    if is_skse_runtime(&module) && has_object(log, &save_markers) {
        let vm = log.vm.clone().unwrap_or_default();
        if vm.overstressed == Some(true) {
            let stacks = vm
                .running_stacks
                .map(|n| format!(", {n} работающих стеков"))
                .unwrap_or_default();
            return Some(format!(
                "Перегрузка Papyrus при сохранении: SKSE упал, записывая ко-сейв, когда скриптовый \
                 движок был перегружен (Overstressed{stacks})"
            ));
        }
        return Some(
            "Вылет при сохранении: SKSE упал, записывая данные скриптов в ко-сейв (.skse)".into(),
        );
    }
    // R2. An actor loaded in the background with a null pointer.
    if is_game_module(&module)
        && has_object(log, &["QueuedCharacter", "QueuedActor"])
        && log
            .access
            .as_ref()
            .is_some_and(|a| a.base_value.is_some_and(|v| v < 0x1000))
    {
        let reg = log
            .access
            .as_ref()
            .and_then(|a| a.base_register.clone())
            .unwrap_or_else(|| "регистр".into());
        let actor = log
            .objects
            .iter()
            .find(|o| o.type_name.starts_with("Character") || o.type_name.starts_with("Actor"))
            .and_then(|o| o.name.clone());
        return Some(match actor {
            Some(a) => {
                format!("Падение при фоновой подгрузке актёра «{a}»: нулевой указатель ({reg} = 0)")
            }
            None => format!("Падение при фоновой подгрузке актёра: нулевой указатель ({reg} = 0)"),
        });
    }
    // R3. A mesh being loaded or drawn.
    let mesh_words = MESH_WORDS;
    if is_game_module(&module) && mesh_words.iter().any(|w| sym.contains(w)) {
        let mesh = log
            .stack
            .iter()
            .chain(log.registers.iter())
            .flat_map(slot_paths)
            .chain(log.objects.iter().filter_map(|o| o.path.clone()))
            .find(|p| lower(p).ends_with(".nif"));
        let what = mesh_words
            .iter()
            .find(|w| sym.contains(*w))
            .copied()
            .unwrap_or("NiNode");
        return Some(match mesh {
            Some(m) => format!(
                "Повреждённый или несовместимый меш: сбой при загрузке ({what}) файла {}",
                m.trim_start_matches("data\\").trim_start_matches("DATA\\")
            ),
            None => {
                format!("Сбой при загрузке или отрисовке меша ({what}); файл в журнале не назван")
            }
        });
    }
    // R4. The memory allocator of Engine Fixes (or the CRT): memory damaged earlier.
    if sym.contains("tbbmalloc") || sym.contains("scalable_") {
        return Some(format!(
            "Повреждение памяти: сбой в распределителе памяти ({module}). Виноват тот, кто испортил \
             память раньше; по журналу его не видно"
        ));
    }
    // R5. A graphics driver.
    if is_driver_module(&module) {
        return Some(format!("Сбой в драйвере видеокарты ({module})"));
    }
    // R6. A C++ exception thrown by a plugin.
    if exc.contains("C++") {
        let thrower = first_mod_frame(log);
        let boost = has_object(log, &["filesystem_error"]);
        return Some(match (thrower, boost) {
            (Some(m), true) => {
                format!("Необработанное исключение C++ в {m}: ошибка работы с файлами")
            }
            (Some(m), false) => format!("Необработанное исключение C++ в {m}"),
            (None, _) => {
                "Необработанное исключение C++; модуль, который его выбросил, не виден".into()
            }
        });
    }
    // R7. A plugin DLL crashed.
    if !module.is_empty() && is_mod_module(&module) && !is_skse_runtime(&module) {
        return Some(format!(
            "{} в плагине SKSE {module}",
            capitalize(&exception_text(&exc))
        ));
    }
    if is_skse_runtime(&module) {
        let via = first_mod_frame(log)
            .map(|m| format!("; ближайший плагин в стеке — {m}"))
            .unwrap_or_default();
        return Some(format!(
            "{} внутри SKSE ({module}){via}",
            capitalize(&exception_text(&exc))
        ));
    }
    // R8. Code executed outside every module: a call through a broken pointer.
    if log.module.is_none() && log.address.is_some() {
        let near = log
            .frames
            .iter()
            .filter_map(|f| f.module.as_deref())
            .find(|m| is_mod_module(m) && !is_skse_runtime(m))
            .map(|m| format!("; рядом в стеке — {m} (слабая улика)"))
            .unwrap_or_default();
        return Some(format!(
            "Переход по испорченному адресу: код выполнялся вне модулей игры ({}){near}",
            exception_text(&exc)
        ));
    }
    // R9. The game's own code, by the function Crash Logger names.
    let areas: [(&str, &str); 9] = [
        ("hkb", "движке анимаций (Havok Behavior)"),
        ("BShkbAnimationGraph", "движке анимаций (Havok Behavior)"),
        ("Keyboard", "обработке ввода с клавиатуры"),
        ("BSInputDevice", "обработке ввода"),
        ("GFx", "интерфейсе (Scaleform)"),
        ("Scaleform", "интерфейсе (Scaleform)"),
        ("BSScript", "скриптовом движке Papyrus"),
        ("bhk", "физике (Havok)"),
        ("hkp", "физике (Havok)"),
    ];
    if is_game_module(&module)
        && let Some((_, area)) = areas.iter().find(|(w, _)| sym.contains(w))
    {
        return Some(format!(
            "{} в {area}; точная причина по журналу неизвестна",
            capitalize(&exception_text(&exc))
        ));
    }
    if exc == "EXCEPTION_STACK_OVERFLOW" {
        return Some("Переполнение стека; модуль-виновник по журналу неизвестен".into());
    }
    let place = if module.is_empty() {
        "неизвестном месте".to_string()
    } else {
        format!(
            "коде игры ({module}+{})",
            log.offset.clone().unwrap_or_default()
        )
    };
    Some(format!(
        "Причина неизвестна: {} в {place}",
        exception_text(&exc)
    ))
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Parses and analyses a log.
pub fn analyze(text: &str) -> Analysis {
    let log = parse(text);
    Analysis {
        format: log.format,
        crash_time: log.crash_time.clone(),
        game_version: log.game_version.clone(),
        logger_version: log.logger_version.clone(),
        signature: signature(&log),
        exception: log.exception.clone(),
        probable_cause: probable_cause(&log),
        suspects: if log.format == LogFormat::Unknown {
            Vec::new()
        } else {
            suspects(&log)
        },
        papyrus_overload: log
            .vm
            .as_ref()
            .is_some_and(|v| v.overstressed == Some(true) && v.frozen == Some(true)),
    }
}

#[cfg(test)]
mod tests;
