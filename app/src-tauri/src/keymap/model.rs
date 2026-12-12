//! «Карта клавиш»: the contract types (`app/src/api/contract.ts`, «Карта клавиш»).

use doryx_insight::keys::{self, Chord, Device};
use serde::{Deserialize, Serialize};

/// `KeyDevice`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyDevice {
    Keyboard,
    Mouse,
    Gamepad,
}

/// `KeyModifier`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyModifier {
    Ctrl,
    Shift,
    Alt,
}

/// `KeyChord`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    pub device: KeyDevice,
    pub code: u32,
    #[serde(default)]
    pub mods: Vec<KeyModifier>,
}

impl KeyChord {
    /// The contract form of a chord (`None` for a code no device has).
    pub fn of(c: Chord) -> Option<KeyChord> {
        let device = match Device::of(c.code)? {
            Device::Keyboard => KeyDevice::Keyboard,
            Device::Mouse => KeyDevice::Mouse,
            Device::Gamepad => KeyDevice::Gamepad,
        };
        let mut mods = Vec::new();
        for (bit, m) in [(keys::CTRL, KeyModifier::Ctrl), (keys::SHIFT, KeyModifier::Shift), (keys::ALT, KeyModifier::Alt)] {
            if c.mods & bit != 0 {
                mods.push(m);
            }
        }
        Some(KeyChord { device, code: c.code, mods })
    }

    /// The engine form; `None` when the device does not match the code.
    pub fn to_chord(&self) -> Option<Chord> {
        let dev = Device::of(self.code)?;
        let want = match self.device {
            KeyDevice::Keyboard => Device::Keyboard,
            KeyDevice::Mouse => Device::Mouse,
            KeyDevice::Gamepad => Device::Gamepad,
        };
        if dev != want {
            return None;
        }
        let mut mods = 0u8;
        for m in &self.mods {
            mods |= match m {
                KeyModifier::Ctrl => keys::CTRL,
                KeyModifier::Shift => keys::SHIFT,
                KeyModifier::Alt => keys::ALT,
            };
        }
        Some(Chord { code: self.code, mods })
    }
}

/// `KeySource`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeySource {
    Game,
    McmHelper,
    McmKeybind,
    SkseIni,
    Json,
    Toml,
    Copy,
    Possible,
}

/// `KeyReliability`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyReliability {
    Exact,
    Schema,
    Possible,
    SaveDefault,
}

/// `KeyCodeSystem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyCodeSystem {
    Dik,
    Vk,
    Name,
    MouseIndex,
    Flag,
    Enum,
    List,
    Combo,
    Game,
}

impl From<keys::CodeSystem> for KeyCodeSystem {
    fn from(c: keys::CodeSystem) -> Self {
        match c {
            keys::CodeSystem::Dik => KeyCodeSystem::Dik,
            keys::CodeSystem::Vk => KeyCodeSystem::Vk,
            keys::CodeSystem::Name => KeyCodeSystem::Name,
            keys::CodeSystem::MouseIndex => KeyCodeSystem::MouseIndex,
            keys::CodeSystem::Flag => KeyCodeSystem::Flag,
            keys::CodeSystem::Enum => KeyCodeSystem::Enum,
            keys::CodeSystem::List => KeyCodeSystem::List,
            keys::CodeSystem::Combo => KeyCodeSystem::Combo,
            keys::CodeSystem::Game => KeyCodeSystem::Game,
        }
    }
}

/// `KeyTrigger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyTrigger {
    Press,
    Hold,
    Double,
    Modifier,
}

impl From<doryx_insight::keymap_schema::Trigger> for KeyTrigger {
    fn from(t: doryx_insight::keymap_schema::Trigger) -> Self {
        use doryx_insight::keymap_schema::Trigger as T;
        match t {
            T::Press => KeyTrigger::Press,
            T::Hold => KeyTrigger::Hold,
            T::Double => KeyTrigger::Double,
            T::Modifier => KeyTrigger::Modifier,
        }
    }
}

/// `KeyBinding.file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyFileRef {
    /// The INI tab's file id (INI files only).
    pub id: Option<String>,
    pub path: String,
    pub rel_path: String,
    pub line: Option<u32>,
    pub sha256: String,
}

/// `KeyBinding`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyBinding {
    pub id: String,
    pub owner: String,
    pub mod_id: Option<u32>,
    pub action: String,
    pub setting: String,
    pub source: KeySource,
    pub reliability: KeyReliability,
    pub file: Option<KeyFileRef>,
    pub raw: String,
    pub code_system: KeyCodeSystem,
    pub chords: Vec<KeyChord>,
    pub trigger: KeyTrigger,
    /// `KeyContext` values.
    pub contexts: Vec<String>,
    pub active: bool,
    pub inactive_reason: Option<String>,
    pub editable: bool,
    pub read_only_reason: Option<String>,
    pub rewritten_by_game: bool,
    pub overridden_copies: Vec<String>,
    pub ignores_conflicts: bool,
    pub note: Option<String>,
}

/// `KeyConflictSeverity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyConflictSeverity {
    Conflict,
    Overlap,
    Info,
}

/// `KeyConflict`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyConflict {
    pub id: String,
    pub chord: KeyChord,
    pub contexts: Vec<String>,
    pub severity: KeyConflictSeverity,
    pub bindings: Vec<String>,
    pub text: String,
    pub ignored: bool,
}

/// `KeyInvisibleMod.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyInvisibleKind {
    ClassicMcm,
    Papyrus,
    SaveGlobal,
}

/// `KeyInvisibleMod`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInvisibleMod {
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub mod_id: Option<u32>,
    pub kind: KeyInvisibleKind,
    pub text: String,
    pub defaults: Vec<KeyBinding>,
}

/// `KeyMap.game`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyGameSource {
    pub source: String,
    pub custom: bool,
}

/// `KeyMap.missingKeys[]`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KeyMissing {
    pub chord: KeyChord,
    pub label: String,
    pub bindings: Vec<String>,
}

/// `KeyMap.stats`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStats {
    pub bindings: u32,
    pub mods: u32,
    pub conflicts: u32,
    pub overlaps: u32,
    pub invisible_mods: u32,
    pub numpad: u32,
}

/// `KeyMap`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyMap {
    pub generation: u64,
    pub profile: String,
    pub game: KeyGameSource,
    pub bindings: Vec<KeyBinding>,
    pub possible: Vec<KeyBinding>,
    pub conflicts: Vec<KeyConflict>,
    pub invisible: Vec<KeyInvisibleMod>,
    pub missing_keys: Vec<KeyMissing>,
    pub stats: KeyStats,
    pub building: bool,
}

/// `KeyRebindPlan.fileChanges[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyFileChange {
    pub file: String,
    pub line: Option<u32>,
    pub before: String,
    pub after: String,
}

/// `KeyRebindPlan`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyRebindPlan {
    pub binding_id: String,
    pub from: String,
    pub to: String,
    pub file_changes: Vec<KeyFileChange>,
    pub new_conflicts: Vec<KeyConflict>,
    pub resolved: Vec<String>,
    pub takes_effect: String,
    pub undo: String,
    pub blocked: Option<String>,
    pub warnings: Vec<String>,
}

/// `suggestFreeKeys` options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeySuggestOptions {
    pub tkl: bool,
    pub limit: u32,
}
