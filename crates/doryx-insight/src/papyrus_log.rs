//! Papyrus logs (`<My Games>\Logs\Script\Papyrus.N.log`) for DXMod's «Пульс Papyrus»: the pure
//! parts (no files, no clock). Spec: `docs\notes\papyrus-pulse-design.md` §2.10, built from the
//! owner's four real logs and the format strings of `SkyrimSE.exe` 1.6.1170 / `PapyrusTweaks.dll`.
//!
//! - **Lines** ([`parse_stamp`]): an entry starts with `[%m/%d/%Y - %I:%M:%S%p] ` (US order and a
//!   12-hour clock even on a `ru-RU` Windows; the format is hard-coded in the exe). `stack:` and
//!   the frames `\t[<self>].<Script>.<Function>() - "<file.psc>" Line <n|?>` follow without a
//!   timestamp. AM/PM is optional: without it [`Clock`] infers the 12-hour wrap from the monotonic
//!   order of the log. Times are naive local seconds ([`naive_secs`]); the app converts them.
//! - **Categories** ([`classify`]): first match wins, in the order of the spec (session, VM,
//!   stress, the load / binding errors, the runtime errors with a stack, other errors, traces).
//! - **Stack dumps** ([`dump_line`]): the header `Suspended stack count is over our warning
//!   threshold, dumping stacks:`, `Dumping stack N:`, the `Waiting on …` state lines, frames, and the
//!   Papyrus Tweaks NG summary `Event: X, Frequency: N` between its start / end banners. None of
//!   these is in the current logs, so the parser takes them with or without a timestamp and with any
//!   indentation (**confirm on the first real dump**).
//! - **Phases** ([`Aggregator`]): main menu until the first `VM is freezing...`; each freeze / thaw
//!   window is a load or a save (a save when the app noted a new `.ess` inside it, [`Aggregator::note_save`]);
//!   a load starts with the burst of entries right before the freeze and is followed by 10 s of
//!   post-load; the rest is play. Errors count «in play» only in the play phase.
//! - **Counters with caps** (§2.5): minute buckets (≤ 1440), at most 5 000 keys `(category, script,
//!   function)` then «прочее», 3 samples per key, a 200-entry ring of recent entries.
//! - **Signal rules** ([`log_signals`], [`queue_growth`]) with the thresholds of §2.2. The Russian
//!   texts are the app's (they need the mod names).

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::ess::{SaveFacts, script_key};

// -------------------------------------------------------------------------------------- time

/// The timestamp of an entry as written (`[11/16/2026 - 05:36:33PM]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    /// As written: 1..=12 with AM/PM, 0..=23 without.
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// `Some(true)` = PM, `Some(false)` = AM, `None` = no (known) designator.
    pub pm: Option<bool>,
}

fn digits(s: &str, min: usize, max: usize) -> Option<u32> {
    if s.len() < min || s.len() > max || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// The timestamp at the start of a line and the text after it (`] ` stripped), or `None` for a
/// line without one (`stack:`, frames, dump lines of some layouts).
pub fn parse_stamp(line: &str) -> Option<(Stamp, &str)> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find(']')?;
    let inner = &rest[..close];
    let (date, time) = inner.split_once(" - ")?;
    let mut d = date.trim().split('/');
    let month = digits(d.next()?, 1, 2)?;
    let day = digits(d.next()?, 1, 2)?;
    let year = digits(d.next()?, 4, 4)? as i32;
    if d.next().is_some() {
        return None;
    }
    let time = time.trim_start();
    let mut t = time.splitn(3, ':');
    let hour = digits(t.next()?, 1, 2)?;
    let minute = digits(t.next()?, 2, 2)?;
    let last = t.next()?;
    if last.len() < 2 || !last.is_char_boundary(2) {
        return None;
    }
    let second = digits(&last[..2], 2, 2)?;
    let designator = last[2..].trim();
    let pm = if designator.eq_ignore_ascii_case("PM") {
        Some(true)
    } else if designator.eq_ignore_ascii_case("AM") {
        Some(false)
    } else {
        None
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60
    {
        return None;
    }
    let text = &rest[close + 1..];
    let text = text.strip_prefix(' ').unwrap_or(text);
    Some((
        Stamp {
            year,
            month,
            day,
            hour,
            minute,
            second,
            pm,
        },
        text,
    ))
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day count since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Naive local seconds since 1970-01-01 00:00 (no time zone).
pub fn naive_secs(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
    days_from_civil(i64::from(y), mo, d) * 86_400 + i64::from(h * 3600 + mi * 60 + s)
}

/// `(year, month, day, hour, minute, second)` of naive local seconds.
pub fn naive_parts(t: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400) as u32;
    let (y, m, d) = civil_from_days(days);
    (y, m, d, secs / 3600, secs / 60 % 60, secs % 60)
}

/// Turns stamps into naive seconds. With AM/PM the hour is exact. Without it (a DLL switched
/// the C runtime locale) an hour of 1..=12 is AM or PM: the one that keeps the log monotonic
/// (time never goes back within a session, up to an hour for a DST change), and for the first
/// stamp the one closer to the anchor (the session's process start).
#[derive(Debug, Clone, Default)]
pub struct Clock {
    last: Option<i64>,
    anchor: Option<i64>,
}

impl Clock {
    pub fn new(anchor: Option<i64>) -> Clock {
        Clock { last: None, anchor }
    }

    pub fn resolve(&mut self, s: &Stamp) -> i64 {
        let at = |h: u32| naive_secs(s.year, s.month, s.day, h, s.minute, s.second);
        let t = match s.pm {
            Some(pm) => at(s.hour % 12 + if pm { 12 } else { 0 }),
            None if s.hour == 0 || s.hour > 12 => at(s.hour),
            None => {
                let (am, pm) = (at(s.hour % 12), at(s.hour % 12 + 12));
                match (self.last, self.anchor) {
                    (Some(last), _) => {
                        let floor = last - 3600;
                        if am >= floor { am } else { pm }
                    }
                    (None, Some(a)) => {
                        if (am - a).abs() <= (pm - a).abs() { am } else { pm }
                    }
                    (None, None) => am,
                }
            }
        };
        self.last = Some(self.last.map_or(t, |l| l.max(t)));
        t
    }
}

// --------------------------------------------------------------------------------- categories

/// What a log entry is (§1.3 / §2.10), in the order the classifier tries them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    /// `Papyrus log opened (PC)`, `Update budget: …`, `Memory page: …`, `Log closed`.
    Session,
    /// `VM is freezing...` / `VM is frozen` / `VM is thawing...`.
    Vm,
    /// Stack dumps, the Papyrus Tweaks summary, a failed suspended-stack write, wait offsets.
    Stress,
    /// `Cannot open store for class "X", missing file?`
    MissingStore,
    /// `Error: Script X cannot be bound to … because the script does not exist…`
    ScriptMissing,
    /// `Error: Unable to bind script X (…) to … because their base types do not match`
    BaseTypeMismatch,
    /// `Error: Unable to link "P" - the parent of "X".`
    LinkFailed,
    /// `Error: Failed to find variable ::V used in X.F()`
    MissingVariable,
    /// `error: Native static function F could find no matching static function on linked type T.`
    NativeUnbound,
    /// `WARNING: Property P on script X … no longer contains that property`
    PropertyGone,
    /// `Error: Property P on script X … is not the right type` / `… the incorrect type`
    PropertyType,
    /// `Error: Cannot call F() on a None object, aborting function call`
    NoneCall,
    /// `Error: File "X.esp" does not exist or is not currently loaded.`
    FileNotLoaded,
    /// `WARNING: Assigning None to a non-object variable named "::tempN"`
    NoneAssign,
    /// Any other `Error` / `WARNING` / `error`.
    OtherError,
    /// Everything else: `Debug.Trace` of mods.
    Trace,
}

impl Category {
    /// Errors and warnings (what «Ошибки скриптов» counts).
    pub fn is_error(self) -> bool {
        !matches!(
            self,
            Category::Session | Category::Vm | Category::Stress | Category::Trace
        )
    }

    /// Errors from loading data and saves (not from running scripts).
    pub fn is_load_kind(self) -> bool {
        matches!(
            self,
            Category::MissingStore
                | Category::ScriptMissing
                | Category::BaseTypeMismatch
                | Category::LinkFailed
                | Category::MissingVariable
                | Category::NativeUnbound
                | Category::PropertyGone
                | Category::PropertyType
        )
    }

    /// Short stable name (`missing-store`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Session => "session",
            Category::Vm => "vm",
            Category::Stress => "stress",
            Category::MissingStore => "missing-store",
            Category::ScriptMissing => "script-missing",
            Category::BaseTypeMismatch => "base-type-mismatch",
            Category::LinkFailed => "link-failed",
            Category::MissingVariable => "missing-variable",
            Category::NativeUnbound => "native-unbound",
            Category::PropertyGone => "property-gone",
            Category::PropertyType => "property-type",
            Category::NoneCall => "none-call",
            Category::FileNotLoaded => "file-not-loaded",
            Category::NoneAssign => "none-assign",
            Category::OtherError => "other-error",
            Category::Trace => "trace",
        }
    }
}

/// A VM line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmEvent {
    Freezing,
    Frozen,
    Thawing,
}

/// The VM line of an entry text, if it is one.
pub fn vm_event(text: &str) -> Option<VmEvent> {
    let t = text.trim();
    if t.starts_with("VM is freezing") {
        Some(VmEvent::Freezing)
    } else if t.starts_with("VM is frozen") {
        Some(VmEvent::Frozen)
    } else if t.starts_with("VM is thawing") {
        Some(VmEvent::Thawing)
    } else {
        None
    }
}

fn is_session(t: &str) -> bool {
    t.contains(" log opened (")
        || t.starts_with("Update budget:")
        || t.starts_with("Memory page:")
        || t.starts_with("Log closed")
}

fn starts_ci(t: &str, p: &str) -> bool {
    t.len() >= p.len() && t.is_char_boundary(p.len()) && t[..p.len()].eq_ignore_ascii_case(p)
}

/// The category of an entry's text (after the timestamp), first match wins (§2.10).
pub fn classify(text: &str) -> Category {
    let t = text.trim();
    if is_session(t) {
        return Category::Session;
    }
    if vm_event(t).is_some() {
        return Category::Vm;
    }
    if dump_line(text, false).is_some() {
        return Category::Stress;
    }
    if t.contains("Cannot open store for class") {
        return Category::MissingStore;
    }
    if t.contains("cannot be bound to")
        && t.contains("because the script does not exist")
        && between(t, "Script ", " cannot be bound").is_some_and(|s| !s.trim().is_empty())
    {
        return Category::ScriptMissing;
    }
    if t.contains("Unable to bind script") && t.contains("base types do not match") {
        return Category::BaseTypeMismatch;
    }
    if t.contains("Unable to link") {
        return Category::LinkFailed;
    }
    if t.contains("Failed to find variable") {
        return Category::MissingVariable;
    }
    if t.contains("Native static function")
        || (t.contains("ative function") && t.contains("will not be bound"))
    {
        return Category::NativeUnbound;
    }
    // A property line without the property's name is another error (as in the note's counts).
    let named = || between(t, "Property ", " on script").is_some_and(|p| !p.trim().is_empty());
    if t.contains("no longer contains that property") && named() {
        return Category::PropertyGone;
    }
    if (t.contains("is not the right type") || t.contains("incorrect type")) && named() {
        return Category::PropertyType;
    }
    if t.contains("Cannot call ") && t.contains("on a None object") {
        return Category::NoneCall;
    }
    if t.contains("File \"") && t.contains("does not exist or is not currently loaded") {
        return Category::FileNotLoaded;
    }
    if t.contains("Assigning None to a non-object variable") {
        return Category::NoneAssign;
    }
    if starts_ci(t, "error")
        || starts_ci(t, "warning")
        || t.contains("Error:")
        || t.contains("error:")
        || t.contains("WARNING:")
    {
        return Category::OtherError;
    }
    Category::Trace
}

// ------------------------------------------------------------------------------------ frames

/// A stack frame: `\t[<self>].<Script>.<Function>() - "<file>" Line <n>` (runtime errors) or
/// `\t<self>.<Script>.<Function>()` (stack dumps).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub script: String,
    pub function: String,
    /// `"<native>"` source (e.g. `Game.GetFormFromFile`).
    pub native: bool,
    /// The FormID in the self object (`[KaiOstimCheck (E94FE9CD)]`), when it has one.
    pub form: Option<u32>,
}

/// The last `(XXXXXXXX)` FormID of a text.
pub fn form_in(text: &str) -> Option<u32> {
    let b = text.as_bytes();
    let mut found = None;
    let mut i = 0;
    while i + 10 <= b.len() {
        if b[i] == b'('
            && b[i + 9] == b')'
            && b[i + 1..i + 9].iter().all(|c| c.is_ascii_hexdigit())
        {
            found = u32::from_str_radix(&text[i + 1..i + 9], 16).ok();
            i += 10;
        } else {
            i += 1;
        }
    }
    found
}

fn ident_ok(s: &str) -> bool {
    !s.is_empty()
        && s
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == ':')
}

/// A frame line (any indentation), or `None`.
pub fn parse_frame(line: &str) -> Option<Frame> {
    let t = line.trim_start_matches(['\t', ' ']);
    let call = t.find("()")?;
    let head = &t[..call];
    let (self_part, chain) = if let Some(rest) = head.strip_prefix('[') {
        // The self object, up to its matching `]`.
        let mut depth = 1usize;
        let mut end = None;
        for (i, c) in rest.char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        (Some(&rest[..end]), rest[end + 1..].strip_prefix('.')?)
    } else if let Some(rest) = head.strip_prefix("<unknown self>.") {
        (None, rest)
    } else {
        (None, head)
    };
    let (before, function) = chain.rsplit_once('.')?;
    let script = before.rsplit('.').next()?;
    if !ident_ok(script) || !ident_ok(function) {
        return None;
    }
    Some(Frame {
        script: script.to_string(),
        function: function.to_string(),
        native: t[call..].contains("\"<native>\""),
        form: self_part.and_then(form_in),
    })
}

// ------------------------------------------------------------------------------- stack dumps

/// A line of a stack dump or of the Papyrus Tweaks summary (format from the binaries' strings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DumpLine {
    /// `Suspended stack count is over our warning threshold, dumping stacks:`
    Header,
    /// `Dumping stack N:`
    Stack(u32),
    /// `Waiting on memory` / `latent function` / `other stack for call` / `… for return`.
    Waiting(String),
    /// `###############Stack Dump Summary Start################`
    SummaryStart,
    /// `###############Stack Dump Summary End##################`
    SummaryEnd,
    /// `Event: X, Frequency: N`
    Event { name: String, frequency: u32 },
    /// A frame of a dumped stack (only inside a dump).
    Frame(Frame),
    /// `\t\t<untranslated stack frame: N>` (only inside a dump).
    Untranslated,
    /// `\t\t\t[name]: value` (only inside a dump).
    Variable,
    /// `Failed to write suspended stack to save game`
    SaveWriteFailed,
    /// `Wait offset for stack ID N is over the maximum - forcing to 1 second before save…`
    WaitOffset,
}

/// The dump line of `text` (after any timestamp). Frames, untranslated frames and variables count
/// only `in_dump`.
pub fn dump_line(text: &str, in_dump: bool) -> Option<DumpLine> {
    let t = text.trim();
    if t.contains("Suspended stack count is over our warning threshold") {
        return Some(DumpLine::Header);
    }
    if let Some(rest) = t.strip_prefix("Dumping stack ") {
        let n: String = rest.chars().take_while(char::is_ascii_digit).collect();
        return Some(DumpLine::Stack(n.parse().unwrap_or(0)));
    }
    if t.contains("Stack Dump Summary Start") {
        return Some(DumpLine::SummaryStart);
    }
    if t.contains("Stack Dump Summary End") {
        return Some(DumpLine::SummaryEnd);
    }
    if let Some(rest) = t.strip_prefix("Event: ")
        && let Some((name, freq)) = rest.rsplit_once(", Frequency: ")
    {
        let n: String = freq.trim().chars().take_while(char::is_ascii_digit).collect();
        return Some(DumpLine::Event {
            name: name.trim().to_string(),
            frequency: n.parse().unwrap_or(0),
        });
    }
    if t.contains("Failed to write suspended stack to save game") {
        return Some(DumpLine::SaveWriteFailed);
    }
    if t.starts_with("Wait offset for stack ID") {
        return Some(DumpLine::WaitOffset);
    }
    if !in_dump {
        return None;
    }
    if t.starts_with("Waiting on ") {
        return Some(DumpLine::Waiting(t.to_string()));
    }
    if t.contains("<untranslated stack frame") {
        return Some(DumpLine::Untranslated);
    }
    let indent = text.len() - text.trim_start_matches(['\t', ' ']).len();
    if indent >= 2 && t.starts_with('[') && t.contains("]: ") && !t.contains("()") {
        return Some(DumpLine::Variable);
    }
    parse_frame(text).map(DumpLine::Frame)
}

// ---------------------------------------------------------------------------- attribution

/// Who an entry is about: the script (and function), and the object's FormID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Subject {
    pub script: Option<String>,
    pub function: Option<String>,
    pub form: Option<u32>,
}

fn between<'a>(t: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = t.find(a)? + a.len();
    let j = t[i..].find(b)? + i;
    Some(&t[i..j])
}

fn word(s: &str) -> Option<String> {
    let w: String = s
        .trim()
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
        .collect();
    (!w.is_empty()).then_some(w)
}

/// The subject of an entry from its text and its stack frames (§1.3 «Attribution»): the script
/// named by load / binding errors, else the first frame that is not native.
pub fn subject(cat: Category, text: &str, frames: &[Frame]) -> Subject {
    let t = text.trim();
    let from_frames = || {
        let f = frames.iter().find(|f| !f.native).or_else(|| frames.first());
        Subject {
            script: f.map(|f| f.script.clone()),
            function: f.map(|f| f.function.clone()),
            form: frames.iter().find_map(|f| f.form),
        }
    };
    match cat {
        Category::MissingStore => Subject {
            script: between(t, "class \"", "\"").and_then(word),
            ..Subject::default()
        },
        Category::ScriptMissing => Subject {
            script: between(t, "Script ", " cannot be bound").and_then(word),
            function: None,
            form: t.find(" because").and_then(|i| form_in(&t[..i])),
        },
        Category::BaseTypeMismatch => Subject {
            script: t
                .find("bind script ")
                .and_then(|i| word(&t[i + "bind script ".len()..])),
            function: None,
            form: t
                .find(") to ")
                .and_then(|i| form_in(&t[i + 2..t.find(" because").unwrap_or(t.len()).max(i + 2)])),
        },
        Category::LinkFailed => Subject {
            script: between(t, "the parent of \"", "\"").and_then(word),
            ..Subject::default()
        },
        Category::MissingVariable => {
            let used = t.find(" used in ").map(|i| &t[i + " used in ".len()..]);
            let (script, function) = match used.and_then(|u| u.split_once('.')) {
                Some((s, f)) => (word(s), word(f)),
                None => (None, None),
            };
            Subject {
                script,
                function,
                form: None,
            }
        }
        Category::NativeUnbound => Subject {
            script: t
                .find("linked type ")
                .and_then(|i| word(&t[i + "linked type ".len()..])),
            function: t
                .find("function ")
                .and_then(|i| word(&t[i + "function ".len()..])),
            form: None,
        },
        Category::PropertyGone | Category::PropertyType => Subject {
            script: between(t, " on script ", " attached").and_then(word),
            function: None,
            form: t.find(" attached to ").and_then(|i| {
                let rest = &t[i..];
                let end = rest.find(" cannot").unwrap_or(rest.len());
                form_in(&rest[..end])
            }),
        },
        Category::NoneCall
        | Category::FileNotLoaded
        | Category::NoneAssign
        | Category::OtherError
        | Category::Stress => from_frames(),
        Category::Session | Category::Vm | Category::Trace => Subject::default(),
    }
}

/// The plugin of a FormID in a load order: `full` = active full plugins in order (index = load
/// order slot `00..FD`), `light` = active light plugins in order (`FE:000..`). `FF` (runtime
/// forms) and slots past the end have none.
pub fn plugin_of_form<'a>(form: u32, full: &'a [String], light: &'a [String]) -> Option<&'a str> {
    let slot = (form >> 24) as usize;
    match slot {
        0xFE => light.get(((form >> 12) & 0xFFF) as usize).map(String::as_str),
        0xFF => None,
        s => full.get(s).map(String::as_str),
    }
}

// ----------------------------------------------------------------------------- aggregation

/// Limits of an [`Aggregator`] (§2.5).
#[derive(Debug, Clone)]
pub struct Config {
    pub max_minutes: usize,
    pub max_keys: usize,
    pub samples: usize,
    pub ring: usize,
    /// Post-load after a load's thaw.
    pub post_load_secs: i64,
    /// Entries at most this far apart belong to one burst (the start of a load).
    pub burst_gap_secs: i64,
    /// A save counts for a freeze window when its time is within the window ± this.
    pub save_slack_secs: i64,
    /// Times kept per key for the repeat-offender rule.
    pub times: usize,
    /// Undo records kept for the burst before a freeze.
    pub max_undo: usize,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            max_minutes: 1440,
            max_keys: 5000,
            samples: 3,
            ring: 200,
            post_load_secs: 10,
            burst_gap_secs: 2,
            save_slack_secs: 2,
            times: 16,
            max_undo: 4000,
        }
    }
}

/// A phase of the session as the log shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// Nothing read yet.
    Waiting,
    MainMenu,
    /// Between `VM is freezing` and `VM is thawing` (a load or a save).
    Frozen,
    PostLoad,
    Playing,
}

/// What a freeze window was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowKind {
    Unknown,
    Load,
    Save,
}

/// A freeze / thaw window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// First entry of the load (the burst before the freeze), or the freeze itself.
    pub start: i64,
    pub freeze: i64,
    pub thaw: Option<i64>,
    pub kind: WindowKind,
    /// Entries from `start` to the end of the thaw's second.
    pub entries: u32,
    /// Entries of the post-load: the 10 s after the thaw's second (loads only).
    pub post: u32,
    /// The phase before the freeze.
    before: Phase,
    /// Play entries moved out of play at the freeze (put back when it was a save).
    moved: Vec<Undo>,
}

impl Window {
    /// Seconds from the start of the load to the thaw.
    pub fn seconds(&self) -> i64 {
        self.thaw.map_or(0, |t| t - self.start)
    }
}

/// A minute of the strip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Minute {
    /// Naive local seconds of the minute's start.
    pub start: i64,
    pub lines: u32,
    pub play_lines: u32,
    /// Errors in the play phase.
    pub errors: u32,
    pub dumps: u32,
    pub load: bool,
    pub save: bool,
    pub crash: bool,
}

/// `(category, script, function)` with lower-case names.
pub type Key = (Category, String, String);

/// Counts of one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counter {
    pub category: Category,
    pub script: String,
    pub function: Option<String>,
    /// The object of the first entry (FormID → plugin).
    pub form: Option<u32>,
    pub count: u32,
    /// In the play phase.
    pub play: u32,
    pub first: i64,
    pub last: i64,
    /// Times of the latest play entries (repeat-offender rule).
    pub times: VecDeque<i64>,
    pub samples: Vec<String>,
}

/// A script.function seen in stack dumps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Holder {
    pub script: String,
    pub function: String,
    /// Dumped stacks whose bottom frame (the event) is this.
    pub stacks: u32,
    /// Frames of dumped stacks with this script.function.
    pub frames: u32,
    /// The biggest Papyrus Tweaks summary frequency.
    pub summary: u32,
    pub last: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Undo {
    key: Option<Key>,
    minute: i64,
    error: bool,
}

#[derive(Debug, Clone)]
struct Pending {
    ts: i64,
    text: String,
    frames: Vec<Frame>,
}

#[derive(Debug, Clone, Default)]
struct Burst {
    start: i64,
    last: i64,
    entries: u32,
    undo: Vec<Undo>,
}

/// Trims a line for a sample: at most 200 characters.
pub fn sample_of(text: &str) -> String {
    let t = text.trim();
    if t.chars().count() <= 200 {
        t.to_string()
    } else {
        let mut s: String = t.chars().take(199).collect();
        s.push('…');
        s
    }
}

/// The incremental parser of one session's log: feed it the bytes as they come.
#[derive(Debug, Clone)]
pub struct Aggregator {
    cfg: Config,
    clock: Clock,
    partial: Vec<u8>,
    cur: Option<Pending>,
    in_dump: bool,
    in_summary: bool,
    stack: Option<Vec<Frame>>,
    burst: Burst,
    post_until: i64,
    second: (i64, u32),
    saves: Vec<i64>,
    /// Text of the first entry (`Papyrus log opened (PC)`).
    pub first_line: Option<String>,
    /// Time of the first entry.
    pub opened: Option<i64>,
    pub phase: Phase,
    pub last_ts: Option<i64>,
    /// Physical lines and timestamped entries.
    pub raw_lines: u64,
    pub entries: u64,
    pub errors: u64,
    pub play_errors: u64,
    pub traces: u64,
    /// `Dumping stack N:` lines (a dump header without them counts once).
    pub dumps: u64,
    pub dump_headers: u64,
    pub dump_frames: u64,
    pub first_dump: Option<i64>,
    pub last_dump: Option<i64>,
    /// Times of `Failed to write suspended stack to save game`.
    pub save_write_failed: Vec<i64>,
    /// Entries in the busiest second.
    pub peak_per_second: u32,
    /// Entries per category.
    pub categories: HashMap<Category, u64>,
    pub minutes: VecDeque<Minute>,
    pub windows: Vec<Window>,
    pub counters: HashMap<Key, Counter>,
    /// Entries of keys past the cap («прочее»).
    pub other: u64,
    pub holders: HashMap<(String, String), Holder>,
    /// The latest Papyrus Tweaks summary: `(Script.Event, frequency)`.
    pub summary: Vec<(String, u32)>,
    summary_open: Vec<(String, u32)>,
    pub ring: VecDeque<String>,
    dump_header_open: bool,
    dump_stacks_in_header: u32,
}

impl Aggregator {
    /// `anchor` = naive local seconds of the session start (for logs without AM/PM).
    pub fn new(cfg: Config, anchor: Option<i64>) -> Aggregator {
        Aggregator {
            cfg,
            clock: Clock::new(anchor),
            partial: Vec::new(),
            cur: None,
            in_dump: false,
            in_summary: false,
            stack: None,
            burst: Burst::default(),
            post_until: 0,
            second: (i64::MIN, 0),
            saves: Vec::new(),
            first_line: None,
            opened: None,
            phase: Phase::Waiting,
            last_ts: None,
            raw_lines: 0,
            entries: 0,
            errors: 0,
            play_errors: 0,
            traces: 0,
            dumps: 0,
            dump_headers: 0,
            dump_frames: 0,
            first_dump: None,
            last_dump: None,
            save_write_failed: Vec::new(),
            peak_per_second: 0,
            categories: HashMap::new(),
            minutes: VecDeque::new(),
            windows: Vec::new(),
            counters: HashMap::new(),
            other: 0,
            holders: HashMap::new(),
            summary: Vec::new(),
            summary_open: Vec::new(),
            ring: VecDeque::new(),
            dump_header_open: false,
            dump_stacks_in_header: 0,
        }
    }

    /// A save written at `t` (naive local seconds): a freeze window around it is a save.
    pub fn note_save(&mut self, t: i64) {
        if !self.saves.contains(&t) {
            self.saves.push(t);
        }
        // A window already closed as a load becomes a save when the save shows up late.
        let slack = self.cfg.save_slack_secs;
        let idx: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| {
                w.kind == WindowKind::Load
                    && w.thaw.is_some_and(|th| t >= w.freeze - slack && t <= th + slack)
            })
            .map(|(i, _)| i)
            .collect();
        for i in idx {
            self.make_save(i);
        }
    }

    /// Feeds bytes; a partial last line waits for its newline (or [`Aggregator::finish`]).
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut data = std::mem::take(&mut self.partial);
        data.extend_from_slice(bytes);
        let mut start = 0;
        while let Some(i) = memchr::memchr(b'\n', &data[start..]) {
            let line = &data[start..start + i];
            let text = String::from_utf8_lossy(line);
            self.line(&text);
            start += i + 1;
        }
        self.partial = data[start..].to_vec();
    }

    /// The end of the log: the pending partial line and the last entry count now.
    pub fn finish(&mut self) {
        if !self.partial.is_empty() {
            let p = std::mem::take(&mut self.partial);
            let text = String::from_utf8_lossy(&p).into_owned();
            self.line(&text);
        }
        self.end_dump();
        self.flush_entry();
    }

    /// Bytes waiting for their newline.
    pub fn pending_bytes(&self) -> usize {
        self.partial.len()
    }

    /// The entry being assembled is complete when nothing more came for a while (the live tail
    /// calls this so a quiet log is not one entry behind).
    pub fn settle(&mut self) {
        self.end_dump();
        self.flush_entry();
    }

    fn line(&mut self, raw: &str) {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        self.raw_lines += 1;
        match parse_stamp(line) {
            Some((st, text)) => {
                let ts = self.clock.resolve(&st);
                let dump = dump_line(text, self.in_dump);
                // A timestamped line always ends the previous entry.
                self.flush_entry();
                match dump {
                    Some(d) if !matches!(d, DumpLine::SaveWriteFailed | DumpLine::WaitOffset) => {
                        self.count_entry(ts, Category::Stress, text, &[]);
                        self.dump(ts, d);
                    }
                    _ => {
                        self.end_dump();
                        self.cur = Some(Pending {
                            ts,
                            text: text.to_string(),
                            frames: Vec::new(),
                        });
                    }
                }
            }
            None => {
                if self.in_dump
                    && let Some(d) = dump_line(line, true)
                {
                    let ts = self.last_ts.unwrap_or(0);
                    self.dump(ts, d);
                    return;
                }
                if !self.in_dump
                    && let Some(d) = dump_line(line, false)
                    && !matches!(d, DumpLine::SaveWriteFailed | DumpLine::WaitOffset)
                {
                    // An untimestamped dump header or summary right after an entry.
                    let ts = self.cur.as_ref().map(|c| c.ts).or(self.last_ts).unwrap_or(0);
                    self.flush_entry();
                    self.dump(ts, d);
                    return;
                }
                self.end_dump();
                if let Some(cur) = self.cur.as_mut() {
                    if let Some(f) = parse_frame(line) {
                        cur.frames.push(f);
                    }
                } else if !line.trim().is_empty() {
                    // Text before any entry (a cut first line): its own entry at the last time.
                    let ts = self.last_ts.unwrap_or(0);
                    self.cur = Some(Pending {
                        ts,
                        text: line.to_string(),
                        frames: Vec::new(),
                    });
                }
            }
        }
    }

    fn flush_entry(&mut self) {
        let Some(e) = self.cur.take() else { return };
        let cat = classify(&e.text);
        self.count_entry(e.ts, cat, &e.text, &e.frames);
        if cat == Category::Stress
            && let Some(d) = dump_line(&e.text, false)
        {
            match d {
                DumpLine::SaveWriteFailed => self.save_write_failed.push(e.ts),
                DumpLine::WaitOffset => {}
                other => self.dump(e.ts, other),
            }
        }
    }

    fn minute_mut(&mut self, ts: i64) -> &mut Minute {
        let start = ts.div_euclid(60) * 60;
        let last = self.minutes.back().map(|m| m.start);
        match last {
            None => self.minutes.push_back(Minute {
                start,
                ..Minute::default()
            }),
            Some(l) if start > l => {
                // Empty minutes in between (bounded by the cap).
                let gap = ((start - l) / 60).min(self.cfg.max_minutes as i64);
                for k in (1..gap).rev() {
                    self.minutes.push_back(Minute {
                        start: start - k * 60,
                        ..Minute::default()
                    });
                }
                self.minutes.push_back(Minute {
                    start,
                    ..Minute::default()
                });
                while self.minutes.len() > self.cfg.max_minutes {
                    self.minutes.pop_front();
                }
            }
            _ => {}
        }
        // Same-second order is kept; an entry from an earlier minute (clock skew) goes to the
        // newest one it can.
        let idx = self
            .minutes
            .iter()
            .rposition(|m| m.start <= start)
            .unwrap_or(0);
        &mut self.minutes[idx]
    }

    fn advance(&mut self, ts: i64) {
        if self.phase == Phase::PostLoad && ts >= self.post_until {
            self.phase = Phase::Playing;
        }
    }

    fn count_entry(&mut self, ts: i64, cat: Category, text: &str, frames: &[Frame]) {
        if self.first_line.is_none() {
            self.first_line = Some(text.trim().to_string());
            self.opened = Some(ts);
        }
        if self.phase == Phase::Waiting {
            self.phase = Phase::MainMenu;
        }
        self.advance(ts);
        self.last_ts = Some(self.last_ts.map_or(ts, |l| l.max(ts)));
        self.entries += 1;
        *self.categories.entry(cat).or_default() += 1;
        if self.second.0 == ts {
            self.second.1 += 1;
        } else {
            self.second = (ts, 1);
        }
        self.peak_per_second = self.peak_per_second.max(self.second.1);
        self.ring.push_back(sample_of(text));
        while self.ring.len() > self.cfg.ring {
            self.ring.pop_front();
        }
        let vm = if cat == Category::Vm { vm_event(text) } else { None };
        // The burst before a freeze (the start of a load).
        if vm != Some(VmEvent::Freezing) {
            if ts - self.burst.last > self.cfg.burst_gap_secs || self.burst.entries == 0 {
                self.burst = Burst {
                    start: ts,
                    last: ts,
                    entries: 0,
                    undo: Vec::new(),
                };
            }
            self.burst.entries += 1;
            self.burst.last = ts;
        }
        {
            let m = self.minute_mut(ts);
            m.lines += 1;
        }
        match vm {
            Some(VmEvent::Freezing) => self.freeze(ts),
            Some(VmEvent::Frozen) => {}
            Some(VmEvent::Thawing) => self.thaw(ts),
            None => {}
        }
        if let Some(w) = self.windows.last_mut() {
            match self.phase {
                Phase::Frozen if vm != Some(VmEvent::Freezing) => w.entries += 1,
                Phase::PostLoad if vm != Some(VmEvent::Thawing) => {
                    if w.thaw == Some(ts) {
                        w.entries += 1;
                    } else {
                        w.post += 1;
                    }
                }
                _ => {}
            }
        }
        if cat == Category::Trace {
            self.traces += 1;
        }
        let playing = self.phase == Phase::Playing;
        if playing {
            self.minute_mut(ts).play_lines += 1;
        }
        let mut undo_key = None;
        if cat.is_error() {
            self.errors += 1;
            if playing {
                self.play_errors += 1;
                self.minute_mut(ts).errors += 1;
            }
            let s = subject(cat, text, frames);
            let script = s.script.unwrap_or_default();
            let key: Key = (
                cat,
                script.to_lowercase(),
                s.function.clone().unwrap_or_default().to_lowercase(),
            );
            let full = !self.counters.contains_key(&key) && self.counters.len() >= self.cfg.max_keys;
            if full {
                self.other += 1;
            } else {
                let (samples, times) = (self.cfg.samples, self.cfg.times);
                let c = self.counters.entry(key.clone()).or_insert_with(|| Counter {
                    category: cat,
                    script: script.clone(),
                    function: s.function.clone(),
                    form: s.form,
                    count: 0,
                    play: 0,
                    first: ts,
                    last: ts,
                    times: VecDeque::new(),
                    samples: Vec::new(),
                });
                c.count += 1;
                c.last = ts;
                if c.form.is_none() {
                    c.form = s.form;
                }
                if c.samples.len() < samples {
                    let sm = sample_of(text);
                    if !c.samples.contains(&sm) {
                        c.samples.push(sm);
                    }
                }
                if playing {
                    c.play += 1;
                    c.times.push_back(ts);
                    while c.times.len() > times {
                        c.times.pop_front();
                    }
                }
                undo_key = Some(key);
            }
        }
        if playing && self.burst.undo.len() < self.cfg.max_undo {
            self.burst.undo.push(Undo {
                key: undo_key,
                minute: ts.div_euclid(60) * 60,
                error: cat.is_error(),
            });
        }
    }

    fn apply_undo(&mut self, u: &Undo, sign: i32) {
        let adj = |v: &mut u32| {
            if sign < 0 {
                *v = v.saturating_sub(1);
            } else {
                *v += 1;
            }
        };
        if let Some(m) = self.minutes.iter_mut().find(|m| m.start == u.minute) {
            adj(&mut m.play_lines);
            if u.error {
                adj(&mut m.errors);
            }
        }
        if u.error {
            if sign < 0 {
                self.play_errors = self.play_errors.saturating_sub(1);
            } else {
                self.play_errors += 1;
            }
        }
        if let Some(k) = &u.key
            && let Some(c) = self.counters.get_mut(k)
        {
            adj(&mut c.play);
        }
    }

    fn freeze(&mut self, ts: i64) {
        let before = self.phase;
        // The burst right before the freeze is the start of a load: out of play for now.
        let recent = ts - self.burst.last <= self.cfg.burst_gap_secs && self.burst.entries > 0;
        let (start, pre, moved) = if recent {
            (
                self.burst.start,
                self.burst.entries,
                std::mem::take(&mut self.burst.undo),
            )
        } else {
            (ts, 0, Vec::new())
        };
        for u in &moved {
            self.apply_undo(u, -1);
        }
        self.windows.push(Window {
            start,
            freeze: ts,
            thaw: None,
            kind: WindowKind::Unknown,
            entries: pre + 1,
            post: 0,
            before,
            moved,
        });
        self.phase = Phase::Frozen;
        self.burst = Burst::default();
    }

    fn thaw(&mut self, ts: i64) {
        let slack = self.cfg.save_slack_secs;
        let Some(i) = self.windows.len().checked_sub(1) else {
            return;
        };
        if self.windows[i].thaw.is_some() {
            return;
        }
        self.windows[i].thaw = Some(ts);
        self.windows[i].entries += 1;
        let freeze = self.windows[i].freeze;
        let saved = self
            .saves
            .iter()
            .any(|&t| t >= freeze - slack && t <= ts + slack);
        if saved {
            self.windows[i].kind = WindowKind::Load; // make_save expects a closed window
            self.phase = resume_phase(self.windows[i].before);
            self.make_save(i);
            self.minute_mut(freeze).save = true;
        } else {
            self.windows[i].kind = WindowKind::Load;
            self.phase = Phase::PostLoad;
            // Entries of the thaw's own second still belong to the load (seconds only).
            self.post_until = ts + self.cfg.post_load_secs + 1;
            self.minute_mut(freeze).load = true;
        }
    }

    /// Turns window `i` (closed as a load) into a save: its burst goes back to play.
    fn make_save(&mut self, i: usize) {
        if self.windows[i].kind == WindowKind::Save {
            return;
        }
        self.windows[i].kind = WindowKind::Save;
        let moved = std::mem::take(&mut self.windows[i].moved);
        for u in &moved {
            self.apply_undo(u, 1);
        }
        let minute = self.windows[i].freeze.div_euclid(60) * 60;
        let load = self
            .windows
            .iter()
            .any(|w| w.kind == WindowKind::Load && w.freeze.div_euclid(60) * 60 == minute);
        if let Some(m) = self.minutes.iter_mut().find(|m| m.start == minute) {
            m.load = load;
            m.save = true;
        }
        // The post-load of the newest window was play after all.
        if i + 1 == self.windows.len() && self.phase == Phase::PostLoad {
            self.phase = resume_phase(self.windows[i].before);
        }
        self.windows[i].post = 0;
    }

    fn dump(&mut self, ts: i64, d: DumpLine) {
        match d {
            DumpLine::Header => {
                self.end_stack();
                self.close_header();
                self.in_dump = true;
                self.dump_headers += 1;
                self.dump_header_open = true;
                self.dump_stacks_in_header = 0;
                self.first_dump.get_or_insert(ts);
                self.last_dump = Some(ts);
            }
            DumpLine::Stack(_) => {
                self.end_stack();
                self.in_dump = true;
                self.stack = Some(Vec::new());
                self.dumps += 1;
                self.dump_stacks_in_header += 1;
                self.first_dump.get_or_insert(ts);
                self.last_dump = Some(ts);
                self.minute_mut(ts).dumps += 1;
            }
            DumpLine::Waiting(_) | DumpLine::Untranslated | DumpLine::Variable => {
                self.in_dump = true;
            }
            DumpLine::Frame(f) => {
                self.in_dump = true;
                self.dump_frames += 1;
                let h = self
                    .holders
                    .entry((f.script.to_lowercase(), f.function.to_lowercase()))
                    .or_insert_with(|| Holder {
                        script: f.script.clone(),
                        function: f.function.clone(),
                        ..Holder::default()
                    });
                h.frames += 1;
                h.last = ts;
                match self.stack.as_mut() {
                    Some(s) => s.push(f),
                    None => self.stack = Some(vec![f]),
                }
            }
            DumpLine::SummaryStart => {
                self.end_stack();
                self.in_dump = true;
                self.in_summary = true;
                self.summary_open.clear();
            }
            DumpLine::Event { name, frequency } => {
                self.in_dump = true;
                self.summary_open.push((name.clone(), frequency));
                let (script, function) = match name.rsplit_once('.') {
                    Some((s, f)) => (s.to_string(), f.to_string()),
                    None => (name.clone(), String::new()),
                };
                let h = self
                    .holders
                    .entry((script.to_lowercase(), function.to_lowercase()))
                    .or_insert_with(|| Holder {
                        script,
                        function,
                        ..Holder::default()
                    });
                h.summary = h.summary.max(frequency);
                h.last = ts;
                self.first_dump.get_or_insert(ts);
                self.last_dump = Some(ts);
                if !self.in_summary {
                    // An `Event:` line without the banner: a summary of its own.
                    self.summary = vec![(name, frequency)];
                }
            }
            DumpLine::SummaryEnd => {
                self.end_stack();
                if !self.summary_open.is_empty() {
                    self.summary = std::mem::take(&mut self.summary_open);
                }
                self.in_summary = false;
            }
            DumpLine::SaveWriteFailed => self.save_write_failed.push(ts),
            DumpLine::WaitOffset => {}
        }
    }

    fn end_stack(&mut self) {
        if let Some(frames) = self.stack.take()
            && let Some(bottom) = frames.last()
        {
            let h = self
                .holders
                .entry((bottom.script.to_lowercase(), bottom.function.to_lowercase()))
                .or_insert_with(|| Holder {
                    script: bottom.script.clone(),
                    function: bottom.function.clone(),
                    ..Holder::default()
                });
            h.stacks += 1;
        }
    }

    /// A header without any `Dumping stack` line counts as one dump.
    fn close_header(&mut self) {
        if self.dump_header_open && self.dump_stacks_in_header == 0 {
            let ts = self.last_dump.unwrap_or(0);
            self.dumps += 1;
            self.minute_mut(ts).dumps += 1;
        }
        self.dump_header_open = false;
    }

    fn end_dump(&mut self) {
        if !self.in_dump {
            return;
        }
        self.end_stack();
        self.close_header();
        if self.in_summary && !self.summary_open.is_empty() {
            self.summary = std::mem::take(&mut self.summary_open);
        }
        self.in_summary = false;
        self.in_dump = false;
    }

    // ------------------------------------------------------------------------------ queries

    /// The current phase at log time `now` (post-load ends by time even without entries).
    pub fn phase_at(&self, now: i64) -> Phase {
        if self.phase == Phase::PostLoad && now >= self.post_until {
            Phase::Playing
        } else {
            self.phase
        }
    }

    /// Loads (windows that were not saves).
    pub fn loads(&self) -> impl Iterator<Item = &Window> {
        self.windows.iter().filter(|w| w.kind == WindowKind::Load)
    }

    pub fn saves(&self) -> impl Iterator<Item = &Window> {
        self.windows.iter().filter(|w| w.kind == WindowKind::Save)
    }

    /// The newest window still frozen.
    pub fn open_window(&self) -> Option<&Window> {
        self.windows.last().filter(|w| w.thaw.is_none())
    }

    /// `(lines, play errors, dumps)` per minute over the last `n` minutes ending at `now`, and
    /// how many of those minutes were play.
    pub fn rates(&self, now: i64, n: i64) -> (f64, f64, f64) {
        let from = now.div_euclid(60) * 60 - (n - 1) * 60;
        let ms: Vec<&Minute> = self.minutes.iter().filter(|m| m.start >= from).collect();
        let play_minutes = ms.iter().filter(|m| m.play_lines > 0).count().max(1) as f64;
        let all_minutes = ms.len().max(1) as f64;
        let lines: u32 = ms.iter().map(|m| m.play_lines).sum();
        let errors: u32 = ms.iter().map(|m| m.errors).sum();
        let dumps: u32 = ms.iter().map(|m| m.dumps).sum();
        (
            f64::from(lines) / play_minutes,
            f64::from(errors) / play_minutes,
            f64::from(dumps) / all_minutes,
        )
    }

    /// The longest run of consecutive minutes with at least `rate` dumps: `(minutes, average
    /// dumps per minute)`, and the run that is still going at the newest minute.
    pub fn dump_runs(&self, rate: u32) -> ((u32, f64), (u32, f64)) {
        let mut best = (0u32, 0f64);
        let mut cur = (0u32, 0u64);
        for m in &self.minutes {
            if m.dumps >= rate {
                cur = (cur.0 + 1, cur.1 + u64::from(m.dumps));
                if cur.0 > best.0 {
                    best = (cur.0, cur.1 as f64 / f64::from(cur.0));
                }
            } else {
                cur = (0, 0);
            }
        }
        let current = if cur.0 > 0 {
            (cur.0, cur.1 as f64 / f64::from(cur.0))
        } else {
            (0, 0.0)
        };
        (best, current)
    }

    /// The biggest dump minute.
    pub fn max_dumps_per_minute(&self) -> u32 {
        self.minutes.iter().map(|m| m.dumps).max().unwrap_or(0)
    }

    /// Holders, biggest first: by stacks / summary frequency, then frames.
    pub fn holders_sorted(&self) -> Vec<&Holder> {
        let mut v: Vec<&Holder> = self.holders.values().collect();
        v.sort_by(|a, b| {
            b.stacks
                .max(b.summary)
                .cmp(&a.stacks.max(a.summary))
                .then(b.frames.cmp(&a.frames))
                .then_with(|| a.script.to_lowercase().cmp(&b.script.to_lowercase()))
        });
        v
    }

    /// The share (0..1) of the dump frames (or, without frames, of the latest summary) of a
    /// holder.
    pub fn dump_share(&self, h: &Holder) -> f64 {
        if self.dump_frames > 0 {
            return f64::from(h.frames) / self.dump_frames as f64;
        }
        let total: u64 = self.summary.iter().map(|(_, f)| u64::from(*f)).sum();
        if total == 0 {
            return 0.0;
        }
        let name = format!("{}.{}", h.script, h.function).to_lowercase();
        let mine: u64 = self
            .summary
            .iter()
            .filter(|(n, _)| n.to_lowercase() == name)
            .map(|(_, f)| u64::from(*f))
            .sum();
        mine as f64 / total as f64
    }

    /// Error counters with play-phase entries, biggest first.
    pub fn play_errors_sorted(&self) -> Vec<&Counter> {
        let mut v: Vec<&Counter> = self.counters.values().filter(|c| c.play > 0).collect();
        v.sort_by(|a, b| {
            b.play
                .cmp(&a.play)
                .then_with(|| a.script.to_lowercase().cmp(&b.script.to_lowercase()))
        });
        v
    }

    /// The error kinds (`category|script`) of the session: what «new compared with the previous
    /// session» compares.
    pub fn kinds(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .counters
            .values()
            .map(|c| kind_of(c.category, &c.script))
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

/// The phase after a save's thaw: where the game was before the freeze.
fn resume_phase(before: Phase) -> Phase {
    match before {
        Phase::Waiting | Phase::MainMenu => Phase::MainMenu,
        _ => Phase::Playing,
    }
}

/// The error kind of a counter: `category|script` (lower case).
pub fn kind_of(cat: Category, script: &str) -> String {
    format!("{}|{}", cat.as_str(), script.to_lowercase())
}

/// The regular period of a counter in play: `(median seconds)` when it repeated at least 3
/// times over at least 2 minutes with a regular period (two thirds of the intervals within half
/// and double the median).
pub fn regular_period(c: &Counter) -> Option<u32> {
    if c.play < 3 || c.times.len() < 3 {
        return None;
    }
    let first = *c.times.front()?;
    let last = *c.times.back()?;
    if last - first < 120 {
        return None;
    }
    let mut gaps: Vec<i64> = c
        .times
        .iter()
        .zip(c.times.iter().skip(1))
        .map(|(a, b)| b - a)
        .collect();
    gaps.sort_unstable();
    let median = gaps[gaps.len() / 2];
    if median <= 0 {
        return None;
    }
    let near = gaps
        .iter()
        .filter(|&&g| g * 2 >= median && g <= median * 2)
        .count();
    (near * 3 >= gaps.len() * 2).then_some(median as u32)
}

// ------------------------------------------------------------------------------------ signals

/// Thresholds of the log signals (§2.2).
#[derive(Debug, Clone)]
pub struct Thresholds {
    /// Sustained dumps: at least this many per minute …
    pub sustained_rate: u32,
    /// … for at least this many consecutive minutes.
    pub sustained_minutes: u32,
    /// One script.event with at least this share of the dump frames names the culprit.
    pub dominant_share: f64,
    /// A dump within this many seconds of the newest entry: overloaded now.
    pub recent_dump_secs: i64,
}

impl Default for Thresholds {
    fn default() -> Thresholds {
        Thresholds {
            sustained_rate: 30,
            sustained_minutes: 5,
            dominant_share: 0.5,
            recent_dump_secs: 300,
        }
    }
}

/// What the log says, with the numbers each signal is based on.
#[derive(Debug, Clone, PartialEq)]
pub enum LogSignal {
    /// Stack dumps in this session (`danger` when sustained or more than the previous session).
    StackDumps {
        dumps: u64,
        first: i64,
        last: i64,
        /// Minutes from the first dump to the newest entry (at least 1).
        minutes: u64,
        /// The sustained run: `(minutes, average per minute)`.
        sustained: Option<(u32, f64)>,
        /// The previous session's dumps when this one has more.
        more_than_prev: Option<u64>,
        danger: bool,
    },
    /// One script.event holds most of the dump frames.
    Dominant {
        script: String,
        function: String,
        share: f64,
        at: i64,
    },
    /// The same error over and over in play.
    Repeat {
        key: Key,
        every: u32,
        count: u32,
        at: i64,
    },
    /// The noise of a load (always summarised, never alerted).
    LoadNoise { entries: u32, seconds: i64, at: i64 },
    /// `Failed to write suspended stack to save game`.
    SaveWriteFailed { at: i64 },
}

/// The log signals of a session (§2.2). `prev_dumps` = the previous session of this profile.
pub fn log_signals(a: &Aggregator, prev_dumps: Option<u64>, th: &Thresholds) -> Vec<LogSignal> {
    let mut out = Vec::new();
    let now = a.last_ts.unwrap_or(0);
    if a.dumps > 0
        && let (Some(first), Some(last)) = (a.first_dump, a.last_dump)
    {
        let (best, _) = a.dump_runs(th.sustained_rate);
        let sustained = (best.0 >= th.sustained_minutes).then_some(best);
        let more = prev_dumps.filter(|p| *p > 0 && a.dumps > *p);
        out.push(LogSignal::StackDumps {
            dumps: a.dumps,
            first,
            last,
            minutes: ((now.max(last) - first) / 60 + 1).max(1) as u64,
            sustained,
            more_than_prev: more,
            danger: sustained.is_some() || more.is_some(),
        });
    }
    if let Some(h) = a.holders_sorted().into_iter().find(|h| a.dump_share(h) >= th.dominant_share) {
        out.push(LogSignal::Dominant {
            script: h.script.clone(),
            function: h.function.clone(),
            share: a.dump_share(h),
            at: h.last,
        });
    }
    let mut repeats: Vec<(&Key, &Counter, u32)> = a
        .counters
        .iter()
        .filter_map(|(k, c)| regular_period(c).map(|p| (k, c, p)))
        .collect();
    repeats.sort_by(|x, y| y.1.play.cmp(&x.1.play).then_with(|| x.0.cmp(y.0)));
    for (k, c, p) in repeats.into_iter().take(5) {
        out.push(LogSignal::Repeat {
            key: k.clone(),
            every: p,
            count: c.play,
            at: c.last,
        });
    }
    if let Some(w) = a.loads().filter(|w| w.thaw.is_some()).last() {
        out.push(LogSignal::LoadNoise {
            entries: w.entries,
            seconds: w.seconds(),
            at: w.start,
        });
    }
    if let Some(&t) = a.save_write_failed.first() {
        out.push(LogSignal::SaveWriteFailed { at: t });
    }
    out
}

/// A queue of suspended stacks of one script.event growing from save to save while a running
/// thread of that script is in the newest save (§2.2 `queue-growth`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueGrowth {
    pub script: String,
    pub event: Option<String>,
    /// Suspended counts of the run, oldest first (at least 3 saves).
    pub counts: Vec<u32>,
    /// `saved_ms` of the first and the newest save of the run.
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    /// Indices (in the input) of the saves of the run.
    pub saves: Vec<usize>,
}

fn group_suspended(f: &SaveFacts, script: &str, event: Option<&str>) -> Option<u32> {
    f.groups
        .iter()
        .find(|g| {
            script_key(&g.script) == script_key(script)
                && g.event.as_deref().map(str::to_lowercase) == event.map(str::to_lowercase)
        })
        .map(|g| g.suspended)
}

/// The growing queues of a character's saves (`saves` oldest first): groups of the newest save
/// with at least `warn` suspended stacks and a running holder, whose count grew strictly over at
/// least 3 consecutive saves ending at the newest one. Biggest first.
pub fn queue_growth(saves: &[&SaveFacts], warn: u32) -> Vec<QueueGrowth> {
    let Some(newest) = saves.last() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for g in newest.groups.iter().filter(|g| g.suspended >= warn) {
        let key = script_key(&g.script);
        let held = newest.running_threads.iter().any(|r| r.scripts.contains(&key));
        if !held {
            continue;
        }
        let mut counts = vec![g.suspended];
        let mut idx = vec![saves.len() - 1];
        for i in (0..saves.len() - 1).rev() {
            match group_suspended(saves[i], &g.script, g.event.as_deref()) {
                Some(c) if c < *counts.last().unwrap_or(&0) => {
                    counts.push(c);
                    idx.push(i);
                }
                _ => break,
            }
        }
        if counts.len() >= 3 {
            counts.reverse();
            idx.reverse();
            out.push(QueueGrowth {
                script: g.script.clone(),
                event: g.event.clone(),
                from_ms: saves[idx[0]].saved_ms,
                to_ms: newest.saved_ms,
                counts,
                saves: idx,
            });
        }
    }
    out.sort_by(|a, b| b.counts.last().cmp(&a.counts.last()));
    out
}

#[cfg(test)]
mod tests;
