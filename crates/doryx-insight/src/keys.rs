//! Key codes of «Карта клавиш» (design note `docs\notes\keymap-design.md` §1.2, §3.2, §4.1).
//!
//! One numbering everywhere — SKSE's: keyboard = DirectInput scan code (`DIK_*`) 1–255, mouse
//! 256–265 (LMB, RMB, MMB, buttons 4–8, wheel up, wheel down), gamepad 266–281 (D-pad up / down
//! / left / right, Start, Back, L3, R3, LB, RB, A, B, X, Y, LT, RT). The scan-code-set-1 values
//! of F13–F24 are named too, so IED's `0x67` reads as F16 (a key no ordinary keyboard has).
//!
//! Values in mod files are written in many systems ([`CodeSystem`]): DIK decimal or hex, Windows
//! virtual-key codes, key names, mouse-button indexes, flags, private enums, VK lists
//! (`17, 16, 123` = Ctrl+Shift+F12), `+` combos of hex DIK (`0x2A+0x2F`). [`parse_value`] reads
//! one into a [`Chord`]; [`print_value`] writes a chord back **in the notation of the value it
//! replaces** (decimal stays decimal, `0x..` keeps its case and width, names stay names, VK stays
//! VK). [`controlmap`] reads the game's `controlmap.txt`.
//!
//! Everything here is panic-free on any input (release builds abort on panic).

/// First mouse code (LMB).
pub const MOUSE_FIRST: u32 = 256;
/// Last mouse code (wheel down).
pub const MOUSE_LAST: u32 = 265;
/// First gamepad code (D-pad up).
pub const PAD_FIRST: u32 = 266;
/// Last gamepad code (RT).
pub const PAD_LAST: u32 = 281;

/// Modifier bits of [`Chord::mods`].
pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;

/// DIK codes of the modifier keys.
pub const DIK_LCTRL: u32 = 0x1D;
pub const DIK_RCTRL: u32 = 0x9D;
pub const DIK_LSHIFT: u32 = 0x2A;
pub const DIK_RSHIFT: u32 = 0x36;
pub const DIK_LALT: u32 = 0x38;
pub const DIK_RALT: u32 = 0xB8;

/// Where a code is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Device {
    Keyboard,
    Mouse,
    Gamepad,
}

impl Device {
    /// The device of a code (`None` for 0 and codes above 281).
    pub fn of(code: u32) -> Option<Device> {
        match code {
            1..=255 => Some(Device::Keyboard),
            MOUSE_FIRST..=MOUSE_LAST => Some(Device::Mouse),
            PAD_FIRST..=PAD_LAST => Some(Device::Gamepad),
            _ => None,
        }
    }

    /// Contract spelling (`KeyDevice`).
    pub fn as_str(self) -> &'static str {
        match self {
            Device::Keyboard => "keyboard",
            Device::Mouse => "mouse",
            Device::Gamepad => "gamepad",
        }
    }
}

/// A key with the modifiers held with it (side-less Ctrl / Shift / Alt).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Chord {
    pub code: u32,
    pub mods: u8,
}

impl Chord {
    /// A key without modifiers.
    pub fn key(code: u32) -> Chord {
        Chord { code, mods: 0 }
    }

    pub fn device(&self) -> Option<Device> {
        Device::of(self.code)
    }

    /// `Ctrl+Shift+F12`, `ЛКМ`, `Геймпад: LB`.
    pub fn label(&self) -> String {
        let mut s = String::new();
        for (bit, name) in [(CTRL, "Ctrl"), (SHIFT, "Shift"), (ALT, "Alt")] {
            if self.mods & bit != 0 {
                s.push_str(name);
                s.push('+');
            }
        }
        s.push_str(&label(self.code));
        s
    }
}

/// The modifier bit a modifier key gives (`0` for other keys).
pub fn modifier_bit(code: u32) -> u8 {
    match code {
        DIK_LCTRL | DIK_RCTRL => CTRL,
        DIK_LSHIFT | DIK_RSHIFT => SHIFT,
        DIK_LALT | DIK_RALT => ALT,
        _ => 0,
    }
}

/// Keyboard blocks (for «свободные клавиши рядом» and the «нет на клавиатуре» strip).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Block {
    /// F1–F12.
    Function,
    /// `` ` `` 1–0 `-` `=`.
    Number,
    /// Letters and the punctuation around them (and the ISO key `OEM_102`).
    Main,
    /// Esc, Tab, Caps, Shift, Ctrl, Alt, Win, Space, Enter, Backspace, Apps.
    Control,
    /// Insert / Home / PgUp / Delete / End / PgDn and the arrows.
    Navigation,
    Numpad,
    /// PrintScreen, ScrollLock, Pause.
    System,
    /// Keys a standard 104/105-key keyboard does not have (F13–F24, Japanese, media keys).
    Extra,
    Mouse,
    Gamepad,
}

/// One named code: (code, label, block, other names it is written as).
type Def = (u32, &'static str, Block, &'static [&'static str]);

use Block::*;

/// DirectInput scan codes (dinput.h, Microsoft «Keyboard Device Enumeration»; F16–F24 from scan
/// code set 1), SKSE's mouse and gamepad numbers (CK wiki «Input Script»).
const DEFS: &[Def] = &[
    (0x01, "Esc", Control, &["Escape"]),
    (0x02, "1", Number, &["D1", "Key1"]),
    (0x03, "2", Number, &["D2", "Key2"]),
    (0x04, "3", Number, &["D3", "Key3"]),
    (0x05, "4", Number, &["D4", "Key4"]),
    (0x06, "5", Number, &["D5", "Key5"]),
    (0x07, "6", Number, &["D6", "Key6"]),
    (0x08, "7", Number, &["D7", "Key7"]),
    (0x09, "8", Number, &["D8", "Key8"]),
    (0x0A, "9", Number, &["D9", "Key9"]),
    (0x0B, "0", Number, &["D0", "Key0"]),
    (0x0C, "-", Number, &["Minus", "OemMinus"]),
    (0x0D, "=", Number, &["Equals", "Plus", "OemPlus"]),
    (0x0E, "Backspace", Control, &["Back", "BackSpace"]),
    (0x0F, "Tab", Control, &[]),
    (0x10, "Q", Main, &[]),
    (0x11, "W", Main, &[]),
    (0x12, "E", Main, &[]),
    (0x13, "R", Main, &[]),
    (0x14, "T", Main, &[]),
    (0x15, "Y", Main, &[]),
    (0x16, "U", Main, &[]),
    (0x17, "I", Main, &[]),
    (0x18, "O", Main, &[]),
    (0x19, "P", Main, &[]),
    (0x1A, "[", Main, &["LBracket", "LeftBracket", "OemOpenBrackets"]),
    (0x1B, "]", Main, &["RBracket", "RightBracket", "OemCloseBrackets"]),
    (0x1C, "Enter", Control, &["Return"]),
    (0x1D, "LCtrl", Control, &["LControl", "LeftControl", "LeftCtrl", "Ctrl", "Control"]),
    (0x1E, "A", Main, &[]),
    (0x1F, "S", Main, &[]),
    (0x20, "D", Main, &[]),
    (0x21, "F", Main, &[]),
    (0x22, "G", Main, &[]),
    (0x23, "H", Main, &[]),
    (0x24, "J", Main, &[]),
    (0x25, "K", Main, &[]),
    (0x26, "L", Main, &[]),
    (0x27, ";", Main, &["Semicolon", "OemSemicolon"]),
    (0x28, "'", Main, &["Apostrophe", "Quote", "OemQuotes"]),
    (0x29, "`", Number, &["Grave", "Tilde", "Backquote", "OemTilde"]),
    (0x2A, "LShift", Control, &["LeftShift", "Shift"]),
    (0x2B, "\\", Main, &["Backslash", "OemBackslash", "OemPipe"]),
    (0x2C, "Z", Main, &[]),
    (0x2D, "X", Main, &[]),
    (0x2E, "C", Main, &[]),
    (0x2F, "V", Main, &[]),
    (0x30, "B", Main, &[]),
    (0x31, "N", Main, &[]),
    (0x32, "M", Main, &[]),
    (0x33, ",", Main, &["Comma", "OemComma"]),
    (0x34, ".", Main, &["Period", "OemPeriod"]),
    (0x35, "/", Main, &["Slash", "OemQuestion"]),
    (0x36, "RShift", Control, &["RightShift"]),
    (0x37, "Num*", Numpad, &["Multiply", "NumpadMultiply", "NumMultiply", "NumpadStar"]),
    (0x38, "LAlt", Control, &["LMenu", "LeftAlt", "Alt"]),
    (0x39, "Space", Control, &["Spacebar"]),
    (0x3A, "CapsLock", Control, &["Capital", "Caps"]),
    (0x3B, "F1", Function, &[]),
    (0x3C, "F2", Function, &[]),
    (0x3D, "F3", Function, &[]),
    (0x3E, "F4", Function, &[]),
    (0x3F, "F5", Function, &[]),
    (0x40, "F6", Function, &[]),
    (0x41, "F7", Function, &[]),
    (0x42, "F8", Function, &[]),
    (0x43, "F9", Function, &[]),
    (0x44, "F10", Function, &[]),
    (0x45, "NumLock", Numpad, &[]),
    (0x46, "ScrollLock", System, &["Scroll"]),
    (0x47, "Num7", Numpad, &["Numpad7"]),
    (0x48, "Num8", Numpad, &["Numpad8"]),
    (0x49, "Num9", Numpad, &["Numpad9"]),
    (0x4A, "Num-", Numpad, &["Subtract", "NumpadMinus", "NumMinus", "NumpadSubtract"]),
    (0x4B, "Num4", Numpad, &["Numpad4"]),
    (0x4C, "Num5", Numpad, &["Numpad5"]),
    (0x4D, "Num6", Numpad, &["Numpad6"]),
    (0x4E, "Num+", Numpad, &["Add", "NumpadPlus", "NumPlus", "NumpadAdd"]),
    (0x4F, "Num1", Numpad, &["Numpad1"]),
    (0x50, "Num2", Numpad, &["Numpad2"]),
    (0x51, "Num3", Numpad, &["Numpad3"]),
    (0x52, "Num0", Numpad, &["Numpad0"]),
    (0x53, "Num.", Numpad, &["Decimal", "NumpadDecimal", "NumDecimal", "NumpadPeriod"]),
    (0x56, "OEM_102", Main, &["Oem102", "IntlBackslash"]),
    (0x57, "F11", Function, &[]),
    (0x58, "F12", Function, &[]),
    (0x64, "F13", Extra, &[]),
    (0x65, "F14", Extra, &[]),
    (0x66, "F15", Extra, &[]),
    (0x67, "F16", Extra, &[]),
    (0x68, "F17", Extra, &[]),
    (0x69, "F18", Extra, &[]),
    (0x6A, "F19", Extra, &[]),
    (0x6B, "F20", Extra, &[]),
    (0x6C, "F21", Extra, &[]),
    (0x6D, "F22", Extra, &[]),
    (0x6E, "F23", Extra, &[]),
    (0x70, "Kana", Extra, &[]),
    (0x73, "AbntC1", Extra, &[]),
    (0x76, "F24", Extra, &[]),
    (0x79, "Convert", Extra, &[]),
    (0x7B, "NoConvert", Extra, &[]),
    (0x7D, "Yen", Extra, &[]),
    (0x7E, "AbntC2", Extra, &[]),
    (0x8D, "Num=", Extra, &["NumpadEquals"]),
    (0x90, "PrevTrack", Extra, &[]),
    (0x91, "At", Extra, &[]),
    (0x92, "Colon", Extra, &[]),
    (0x93, "Underline", Extra, &[]),
    (0x94, "Kanji", Extra, &[]),
    (0x95, "Stop", Extra, &[]),
    (0x96, "Ax", Extra, &[]),
    (0x97, "Unlabeled", Extra, &[]),
    (0x99, "NextTrack", Extra, &[]),
    (0x9C, "NumEnter", Numpad, &["NumpadEnter"]),
    (0x9D, "RCtrl", Control, &["RControl", "RightControl", "RightCtrl"]),
    (0xA0, "Mute", Extra, &[]),
    (0xA1, "Calculator", Extra, &[]),
    (0xA2, "PlayPause", Extra, &[]),
    (0xA4, "MediaStop", Extra, &[]),
    (0xAE, "VolumeDown", Extra, &[]),
    (0xB0, "VolumeUp", Extra, &[]),
    (0xB2, "WebHome", Extra, &[]),
    (0xB3, "Num,", Extra, &["NumpadComma"]),
    (0xB5, "Num/", Numpad, &["Divide", "NumpadDivide", "NumDivide", "NumSlash", "NumpadSlash"]),
    (0xB7, "PrintScreen", System, &["SysRq", "PrtSc", "Snapshot", "Print", "PrintScr"]),
    (0xB8, "RAlt", Control, &["RMenu", "RightAlt", "AltGr"]),
    (0xC5, "Pause", System, &["Break"]),
    (0xC7, "Home", Navigation, &[]),
    (0xC8, "Up", Navigation, &["UpArrow", "ArrowUp"]),
    (0xC9, "PgUp", Navigation, &["PageUp", "Prior"]),
    (0xCB, "Left", Navigation, &["LeftArrow", "ArrowLeft"]),
    (0xCD, "Right", Navigation, &["RightArrow", "ArrowRight"]),
    (0xCF, "End", Navigation, &[]),
    (0xD0, "Down", Navigation, &["DownArrow", "ArrowDown"]),
    (0xD1, "PgDn", Navigation, &["PageDown", "Next"]),
    (0xD2, "Insert", Navigation, &["Ins"]),
    (0xD3, "Delete", Navigation, &["Del"]),
    (0xDB, "LWin", Control, &["LeftWin", "LWindows", "LeftWindows"]),
    (0xDC, "RWin", Control, &["RightWin", "RWindows", "RightWindows"]),
    (0xDD, "Apps", Control, &["Menu", "AppMenu", "Application"]),
    (0xDE, "Power", Extra, &[]),
    (0xDF, "Sleep", Extra, &[]),
    (0xE3, "Wake", Extra, &[]),
    (0xE5, "WebSearch", Extra, &[]),
    (0xE6, "WebFavorites", Extra, &[]),
    (0xE7, "WebRefresh", Extra, &[]),
    (0xE8, "WebStop", Extra, &[]),
    (0xE9, "WebForward", Extra, &[]),
    (0xEA, "WebBack", Extra, &[]),
    (0xEB, "MyComputer", Extra, &[]),
    (0xEC, "Mail", Extra, &[]),
    (0xED, "MediaSelect", Extra, &[]),
    (256, "LMB", Mouse, &["Mouse1", "LeftMouse", "LButton", "MouseLeft", "LeftClick"]),
    (257, "RMB", Mouse, &["Mouse2", "RightMouse", "RButton", "MouseRight", "RightClick"]),
    (258, "MMB", Mouse, &["Mouse3", "MiddleMouse", "MButton", "MouseMiddle"]),
    (259, "Mouse4", Mouse, &["XButton1", "MouseX1"]),
    (260, "Mouse5", Mouse, &["XButton2", "MouseX2"]),
    (261, "Mouse6", Mouse, &[]),
    (262, "Mouse7", Mouse, &[]),
    (263, "Mouse8", Mouse, &[]),
    (264, "WheelUp", Mouse, &["MouseWheelUp"]),
    (265, "WheelDown", Mouse, &["MouseWheelDown"]),
    (266, "DPadUp", Gamepad, &["DpadUp", "PadUp"]),
    (267, "DPadDown", Gamepad, &["DpadDown", "PadDown"]),
    (268, "DPadLeft", Gamepad, &["DpadLeft", "PadLeft"]),
    (269, "DPadRight", Gamepad, &["DpadRight", "PadRight"]),
    (270, "Start", Gamepad, &["Menu"]),
    (271, "Back", Gamepad, &["Select", "View"]),
    (272, "L3", Gamepad, &["LS", "LeftThumb", "LThumb", "LeftStick"]),
    (273, "R3", Gamepad, &["RS", "RightThumb", "RThumb", "RightStick"]),
    (274, "LB", Gamepad, &["LeftShoulder", "L1"]),
    (275, "RB", Gamepad, &["RightShoulder", "R1"]),
    (276, "A", Gamepad, &[]),
    (277, "B", Gamepad, &[]),
    (278, "X", Gamepad, &[]),
    (279, "Y", Gamepad, &[]),
    (280, "LT", Gamepad, &["LeftTrigger", "L2"]),
    (281, "RT", Gamepad, &["RightTrigger", "R2"]),
];

fn def(code: u32) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.0 == code)
}

/// The name of a code (`F1`, `Num1`, `LMB`, `LB`); unknown keyboard codes as `DIK 0x54`.
pub fn name(code: u32) -> String {
    match def(code) {
        Some(d) => d.1.to_string(),
        None => format!("DIK 0x{code:02X}"),
    }
}

/// A label for Russian texts: keyboard names as they are, mouse and gamepad in Russian.
pub fn label(code: u32) -> String {
    match code {
        256 => "ЛКМ".into(),
        257 => "ПКМ".into(),
        258 => "Колёсико (нажатие)".into(),
        259..=263 => format!("Мышь {}", code - 255),
        264 => "Колёсико вверх".into(),
        265 => "Колёсико вниз".into(),
        266 => "Геймпад: крестовина ↑".into(),
        267 => "Геймпад: крестовина ↓".into(),
        268 => "Геймпад: крестовина ←".into(),
        269 => "Геймпад: крестовина →".into(),
        270..=PAD_LAST => format!("Геймпад: {}", name(code)),
        _ => name(code),
    }
}

/// The keyboard block of a code (`None`: not a named code).
pub fn block(code: u32) -> Option<Block> {
    def(code).map(|d| d.2)
}

/// A key of a standard full keyboard (104/105 keys, the ISO key included). Codes of F13–F24,
/// Japanese and media keys, and unnamed codes are not.
pub fn on_keyboard(code: u32) -> bool {
    matches!(block(code), Some(b) if !matches!(b, Extra | Mouse | Gamepad))
}

/// A numpad key (missing on a keyboard without the numpad, «TKL»).
pub fn is_numpad(code: u32) -> bool {
    block(code) == Some(Numpad)
}

/// Every keyboard code of a full keyboard, mouse and gamepad code, in table order.
pub fn all_codes() -> impl Iterator<Item = u32> {
    DEFS.iter().map(|d| d.0)
}

fn norm_name(s: &str) -> String {
    let t = s.trim();
    let t = strip_ci(t, "VK_").or_else(|| strip_ci(t, "DIK_")).or_else(|| strip_ci(t, "KEY_")).unwrap_or(t);
    t.chars().filter(|c| !matches!(c, ' ' | '_')).flat_map(char::to_lowercase).collect()
}

fn strip_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| s.get(prefix.len()..)).flatten()
}

/// A code by name (`F1`, `End`, `PageUp`, `VK_F2`, `LB`), case-insensitive. `device`: which
/// device's names win when a name is used by several (`A`, `Back`, `Menu`); keyboard first
/// without a hint.
pub fn parse_name(s: &str, device: Option<Device>) -> Option<u32> {
    let n = norm_name(s);
    if n.is_empty() || n.len() > 32 {
        return None;
    }
    // Every name and alias, normalised once.
    static INDEX: std::sync::OnceLock<std::collections::HashMap<String, Vec<u32>>> = std::sync::OnceLock::new();
    let index = INDEX.get_or_init(|| {
        let mut m: std::collections::HashMap<String, Vec<u32>> = std::collections::HashMap::new();
        for d in DEFS {
            for name in std::iter::once(d.1).chain(d.3.iter().copied()) {
                let list = m.entry(norm_name(name)).or_default();
                if !list.contains(&d.0) {
                    list.push(d.0);
                }
            }
        }
        m
    });
    let mut found: Vec<u32> = index.get(&n).cloned().unwrap_or_default();
    if found.is_empty() {
        // `Numpad 7`, `Num 7`.
        if let Some(rest) = n.strip_prefix("numpad").or_else(|| n.strip_prefix("num"))
            && rest.len() == 1
            && let Some(c) = rest.chars().next()
            && c.is_ascii_digit()
        {
            return DEFS.iter().find(|d| d.1 == format!("Num{c}")).map(|d| d.0);
        }
        return None;
    }
    let want = device.unwrap_or(Device::Keyboard);
    found.sort_by_key(|c| Device::of(*c) != Some(want));
    found.first().copied()
}

// ---------------------------------------------------------------------------- VK

/// Windows virtual-key code ↔ DIK for the keys both have (generic Shift / Ctrl / Alt first so a
/// DIK left modifier prints as the generic VK).
const VK: &[(u32, u32)] = &[
    (0x01, 256),
    (0x02, 257),
    (0x04, 258),
    (0x05, 259),
    (0x06, 260),
    (0x08, 0x0E),
    (0x09, 0x0F),
    (0x0D, 0x1C),
    (0x10, 0x2A),
    (0x11, 0x1D),
    (0x12, 0x38),
    (0x13, 0xC5),
    (0x14, 0x3A),
    (0x1B, 0x01),
    (0x20, 0x39),
    (0x21, 0xC9),
    (0x22, 0xD1),
    (0x23, 0xCF),
    (0x24, 0xC7),
    (0x25, 0xCB),
    (0x26, 0xC8),
    (0x27, 0xCD),
    (0x28, 0xD0),
    (0x2C, 0xB7),
    (0x2D, 0xD2),
    (0x2E, 0xD3),
    (0x30, 0x0B),
    (0x31, 0x02),
    (0x32, 0x03),
    (0x33, 0x04),
    (0x34, 0x05),
    (0x35, 0x06),
    (0x36, 0x07),
    (0x37, 0x08),
    (0x38, 0x09),
    (0x39, 0x0A),
    (0x41, 0x1E),
    (0x42, 0x30),
    (0x43, 0x2E),
    (0x44, 0x20),
    (0x45, 0x12),
    (0x46, 0x21),
    (0x47, 0x22),
    (0x48, 0x23),
    (0x49, 0x17),
    (0x4A, 0x24),
    (0x4B, 0x25),
    (0x4C, 0x26),
    (0x4D, 0x32),
    (0x4E, 0x31),
    (0x4F, 0x18),
    (0x50, 0x19),
    (0x51, 0x10),
    (0x52, 0x13),
    (0x53, 0x1F),
    (0x54, 0x14),
    (0x55, 0x16),
    (0x56, 0x2F),
    (0x57, 0x11),
    (0x58, 0x2D),
    (0x59, 0x15),
    (0x5A, 0x2C),
    (0x5B, 0xDB),
    (0x5C, 0xDC),
    (0x5D, 0xDD),
    (0x60, 0x52),
    (0x61, 0x4F),
    (0x62, 0x50),
    (0x63, 0x51),
    (0x64, 0x4B),
    (0x65, 0x4C),
    (0x66, 0x4D),
    (0x67, 0x47),
    (0x68, 0x48),
    (0x69, 0x49),
    (0x6A, 0x37),
    (0x6B, 0x4E),
    (0x6D, 0x4A),
    (0x6E, 0x53),
    (0x6F, 0xB5),
    (0x70, 0x3B),
    (0x71, 0x3C),
    (0x72, 0x3D),
    (0x73, 0x3E),
    (0x74, 0x3F),
    (0x75, 0x40),
    (0x76, 0x41),
    (0x77, 0x42),
    (0x78, 0x43),
    (0x79, 0x44),
    (0x7A, 0x57),
    (0x7B, 0x58),
    (0x7C, 0x64),
    (0x7D, 0x65),
    (0x7E, 0x66),
    (0x7F, 0x67),
    (0x80, 0x68),
    (0x81, 0x69),
    (0x82, 0x6A),
    (0x83, 0x6B),
    (0x84, 0x6C),
    (0x85, 0x6D),
    (0x86, 0x6E),
    (0x87, 0x76),
    (0x90, 0x45),
    (0x91, 0x46),
    (0xA0, 0x2A),
    (0xA1, 0x36),
    (0xA2, 0x1D),
    (0xA3, 0x9D),
    (0xA4, 0x38),
    (0xA5, 0xB8),
    (0xBA, 0x27),
    (0xBB, 0x0D),
    (0xBC, 0x33),
    (0xBD, 0x0C),
    (0xBE, 0x34),
    (0xBF, 0x35),
    (0xC0, 0x29),
    (0xDB, 0x1A),
    (0xDC, 0x2B),
    (0xDD, 0x1B),
    (0xDE, 0x28),
    (0xE2, 0x56),
];

/// DIK (SKSE numbering) of a virtual-key code.
pub fn vk_to_code(vk: u32) -> Option<u32> {
    VK.iter().find(|(v, _)| *v == vk).map(|(_, d)| *d)
}

/// Virtual-key code of a DIK (SKSE numbering).
pub fn code_to_vk(code: u32) -> Option<u32> {
    VK.iter().find(|(_, d)| *d == code).map(|(v, _)| *v)
}

// ------------------------------------------------------------------- code systems

/// How a value is written in its file (contract `KeyCodeSystem`; `skse` is read as `dik`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodeSystem {
    /// DIK scan code, decimal or hex, SKSE's mouse / gamepad numbers included.
    Dik,
    /// Windows virtual-key code.
    Vk,
    /// A key name (`F1`, `End`, `LB`).
    Name,
    /// 0-based mouse button (0 = LMB, 1 = RMB…).
    MouseIndex,
    /// A modifier flag (`1` / `true`).
    Flag,
    /// A private table of the schema.
    Enum,
    /// A list of VK codes, modifiers first (`17, 16, 123`).
    List,
    /// `+`-joined hex DIK codes (`0x2A+0x2F`).
    Combo,
    /// The game's `controlmap.txt`.
    Game,
}

impl CodeSystem {
    pub fn parse(s: &str) -> Option<CodeSystem> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "dik" | "skse" | "dx" | "scancode" => CodeSystem::Dik,
            "vk" => CodeSystem::Vk,
            "name" => CodeSystem::Name,
            "mouse-index" => CodeSystem::MouseIndex,
            "flag" => CodeSystem::Flag,
            "enum" => CodeSystem::Enum,
            "list" => CodeSystem::List,
            "combo" => CodeSystem::Combo,
            "game" => CodeSystem::Game,
            _ => return None,
        })
    }

    /// Contract spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            CodeSystem::Dik => "dik",
            CodeSystem::Vk => "vk",
            CodeSystem::Name => "name",
            CodeSystem::MouseIndex => "mouse-index",
            CodeSystem::Flag => "flag",
            CodeSystem::Enum => "enum",
            CodeSystem::List => "list",
            CodeSystem::Combo => "combo",
            CodeSystem::Game => "game",
        }
    }
}

/// What a value means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    /// One of the «not bound» values.
    Unbound,
    Chord(Chord),
    /// «The game's own key for this event» (a table entry with `gameEvent`).
    GameEvent(String),
    /// Does not read in its code system (shown raw, read-only).
    Bad,
}

/// One entry of a private table: the written value and what it means (a key code, a modifier
/// bit set, or nothing = unbound).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumEntry {
    pub value: String,
    pub code: Option<u32>,
    pub mods: u8,
    /// The game's event whose key this value means (SkyParkour's «Jump Key»).
    pub game_event: Option<String>,
}

/// Facts a value is read and written with.
#[derive(Debug, Clone, Default)]
pub struct ValueOpts<'a> {
    /// Values that mean «not bound» (the schema's; empty: none is assumed).
    pub unbound: &'a [String],
    /// A name table of the schema (name → code); the built-in names otherwise.
    pub names: &'a [(String, u32)],
    /// The private table (`enum`).
    pub table: &'a [EnumEntry],
    /// Whose names win for ambiguous ones (`A` on a gamepad field).
    pub device: Option<Device>,
    /// The code system of each element of a `list` / `combo` (`list`: VK, `combo`: DIK by
    /// default).
    pub items: Option<CodeSystem>,
    /// A `name` value may also be a number: a Windows VK code (the mod says so).
    pub numeric_vk: bool,
}

/// An integer as written: decimal (optionally negative) or `0x` hex.
pub fn parse_int(s: &str) -> Option<i64> {
    let t = s.trim().trim_matches('"').trim();
    if let Some(h) = strip_ci(t, "0x") {
        if h.is_empty() || h.len() > 8 {
            return None;
        }
        return i64::from_str_radix(h, 16).ok();
    }
    if t.is_empty() || t.len() > 12 {
        return None;
    }
    t.parse::<i64>().ok()
}

fn is_unbound(raw: &str, unbound: &[String]) -> bool {
    let t = raw.trim().trim_matches('"').trim();
    unbound.iter().any(|u| {
        let u = u.trim();
        u.eq_ignore_ascii_case(t) || matches!((parse_int(u), parse_int(t)), (Some(a), Some(b)) if a == b)
    })
}

fn valid_code(n: i64) -> Option<u32> {
    u32::try_from(n).ok().filter(|c| (1..=PAD_LAST).contains(c))
}

/// Reads a key value. A modifier flag reads as a chord with `mods` set and code 0 (see
/// [`parse_flag`] for the flag itself).
pub fn parse_value(raw: &str, sys: CodeSystem, o: &ValueOpts<'_>) -> Parsed {
    if raw.len() > 256 {
        return Parsed::Bad;
    }
    if is_unbound(raw, o.unbound) {
        return Parsed::Unbound;
    }
    let t = raw.trim().trim_matches('"').trim();
    let chord = match sys {
        CodeSystem::Dik | CodeSystem::Game => parse_int(t).and_then(valid_code).map(Chord::key),
        // A VK of a modifier key alone is that key.
        CodeSystem::Vk => parse_int(t).and_then(|n| u32::try_from(n).ok()).and_then(vk_to_code).map(Chord::key),
        CodeSystem::Name => {
            let from_table = o.names.iter().find(|(n, _)| n.trim().eq_ignore_ascii_case(t)).map(|(_, c)| *c);
            let vk = || {
                o.numeric_vk
                    .then(|| parse_int(t).and_then(|n| u32::try_from(n).ok()).and_then(vk_to_code))
                    .flatten()
            };
            from_table.or_else(|| parse_name(t, o.device)).or_else(vk).map(Chord::key)
        }
        // A table (the schema's) decides; else 0 = LMB, 1 = RMB…
        CodeSystem::MouseIndex if !o.table.is_empty() => match table_entry(o.table, t) {
            Some(EnumEntry { game_event: Some(ev), .. }) => return Parsed::GameEvent(ev.clone()),
            Some(e) => e.code.map(Chord::key),
            None => None,
        },
        CodeSystem::MouseIndex => parse_int(t)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n <= MOUSE_LAST - MOUSE_FIRST)
            .map(|n| Chord::key(MOUSE_FIRST + n)),
        CodeSystem::Flag => parse_flag(t).map(|_| Chord { code: 0, mods: 0 }),
        CodeSystem::Enum => match table_entry(o.table, t) {
            Some(EnumEntry { game_event: Some(ev), .. }) => return Parsed::GameEvent(ev.clone()),
            Some(e) => Some(Chord { code: e.code.unwrap_or(0), mods: e.mods }),
            None => None,
        },
        CodeSystem::List => parse_list(t, o.items.unwrap_or(CodeSystem::Vk)),
        CodeSystem::Combo => parse_combo(t, o.items.unwrap_or(CodeSystem::Dik)),
    };
    match chord {
        Some(c) if c.code == 0 && c.mods == 0 && sys == CodeSystem::Enum => Parsed::Unbound,
        Some(c) => Parsed::Chord(c),
        None => Parsed::Bad,
    }
}

/// A flag (`1`, `0`, `true`, `false`, `yes`, `no`, `on`, `off`).
pub fn parse_flag(raw: &str) -> Option<bool> {
    let t = raw.trim().trim_matches('"').trim().to_ascii_lowercase();
    match t.as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" | "" => Some(false),
        _ => parse_int(&t).map(|n| n != 0),
    }
}

/// The table entry of a written value (as text, or as the same number).
fn table_entry<'a>(table: &'a [EnumEntry], t: &str) -> Option<&'a EnumEntry> {
    table
        .iter()
        .find(|e| e.value.trim().eq_ignore_ascii_case(t) || matches!((parse_int(&e.value), parse_int(t)), (Some(a), Some(b)) if a == b))
}

/// One element of a list / combo in its code system.
fn item_code(tok: &str, items: CodeSystem) -> Option<u32> {
    let n = parse_int(tok)?;
    match items {
        CodeSystem::Vk => vk_to_code(u32::try_from(n).ok()?),
        _ => valid_code(n),
    }
}

/// `17, 16, 123` (VK codes by default; the modifier keys among them are the modifiers).
fn parse_list(t: &str, items: CodeSystem) -> Option<Chord> {
    let tokens: Vec<&str> = t.split([',', ' ', '\t', ';', '+']).filter(|s| !s.trim().is_empty()).collect();
    if tokens.is_empty() || tokens.len() > 8 {
        return None;
    }
    let mut mods = 0u8;
    let mut key: Option<u32> = None;
    for tok in tokens {
        let code = item_code(tok, items)?;
        let bit = modifier_bit(code);
        if bit != 0 && key.is_none() {
            mods |= bit;
            // A modifier alone is that key (`16` = Shift); remember it until a key follows.
            continue;
        }
        if key.is_some() {
            return None;
        }
        key = Some(code);
    }
    match key {
        Some(code) => Some(Chord { code, mods }),
        // Only modifiers: the last one is the key.
        None => {
            let code = if mods & ALT != 0 {
                DIK_LALT
            } else if mods & SHIFT != 0 {
                DIK_LSHIFT
            } else {
                DIK_LCTRL
            };
            Some(Chord { code, mods: mods & !modifier_bit(code) })
        }
    }
}

/// `0x2A+0x2F` (DIK codes by default; modifier keys before the key are the modifiers).
fn parse_combo(t: &str, items: CodeSystem) -> Option<Chord> {
    let tokens: Vec<&str> = t.split('+').map(str::trim).collect();
    if tokens.is_empty() || tokens.len() > 4 || tokens.iter().any(|x| x.is_empty()) {
        return None;
    }
    let codes: Option<Vec<u32>> = tokens.iter().map(|x| item_code(x, items)).collect();
    let codes = codes?;
    let (&key, mods_part) = codes.split_last()?;
    let mut mods = 0u8;
    for &c in mods_part {
        let bit = modifier_bit(c);
        if bit == 0 {
            return None;
        }
        mods |= bit;
    }
    Some(Chord { code: key, mods })
}

// ------------------------------------------------------------------------- printing

/// How a number was written: hex or decimal; for hex the prefix as written (`0x` / `0X`), the
/// case of the letter digits and the digit count (at least 2: `0xD2` → Backspace is `0x0E`,
/// `0x0` → `0x0E`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Notation {
    hex: bool,
    prefix: String,
    upper: bool,
    width: usize,
}

/// The notation of one written number. `whole` is the whole value it belongs to: when this
/// number has no letter digits (`0x38`), the case comes from the other numbers of the value
/// (`0x2a+0x38` stays lower-case), else upper.
fn notation_in(token: &str, whole: &str) -> Notation {
    let t = token.trim().trim_matches('"').trim();
    let case_of = |s: &str| {
        if s.chars().any(|c| c.is_ascii_lowercase()) {
            Some(false)
        } else if s.chars().any(|c| c.is_ascii_uppercase()) {
            Some(true)
        } else {
            None
        }
    };
    match t.get(..2) {
        Some(p) if p.eq_ignore_ascii_case("0x") => {
            let digits = t.get(2..).unwrap_or("");
            // The other hex numbers of the value, their `0x` prefixes left out.
            let others: String = whole
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter_map(|w| strip_ci(w, "0x"))
                .collect();
            let upper = case_of(digits).or_else(|| case_of(&others)).unwrap_or(true);
            Notation { hex: true, prefix: p.to_string(), upper, width: digits.len().max(2) }
        }
        _ => Notation { hex: false, prefix: String::new(), upper: true, width: 0 },
    }
}

fn notation(raw: &str) -> Notation {
    notation_in(raw, raw)
}

fn print_in(n: u32, nt: &Notation) -> String {
    if !nt.hex {
        return n.to_string();
    }
    let digits = if nt.upper { format!("{n:X}") } else { format!("{n:x}") };
    let mut s = nt.prefix.clone();
    for _ in digits.len()..nt.width {
        s.push('0');
    }
    s.push_str(&digits);
    s
}

fn print_number(n: u32, raw: &str) -> String {
    print_in(n, &notation(raw))
}

/// The notation of each element of a list / combo written anew: the key (last) takes the old
/// key's notation, a modifier the old modifier's at its place, else the old first element's —
/// each element keeps its own (`42+47` stays decimal, `0x2A+0x2F` hex). `fallback` when the old
/// value is empty.
fn element_notations(tokens: &[&str], whole: &str, count: usize, fallback: &str) -> Vec<Notation> {
    let toks: Vec<&str> = tokens.iter().copied().filter(|t| !t.trim().is_empty()).collect();
    let pick = |t: Option<&&str>| match t {
        Some(t) => notation_in(t, whole),
        None => notation(fallback),
    };
    (0..count)
        .map(|i| {
            if i + 1 == count {
                pick(toks.last())
            } else if i + 1 < toks.len() {
                pick(toks.get(i))
            } else {
                pick(toks.first())
            }
        })
        .collect()
}

/// Writes a chord (`None` = unbind) as the value it replaces (`raw`) was written. Errors are
/// Russian. A key value never carries modifiers here (they live in their own fields), except
/// in `list` / `combo` / `enum`.
pub fn print_value(chord: Option<Chord>, sys: CodeSystem, raw: &str, o: &ValueOpts<'_>) -> Result<String, String> {
    let Some(c) = chord else {
        return o
            .unbound
            .first()
            .cloned()
            .ok_or_else(|| "DXMod не знает, какое значение у этого мода значит «не назначена» — снять клавишу нельзя.".into());
    };
    let no_mods = |c: Chord| {
        if c.mods != 0 {
            Err("Этот мод не поддерживает Ctrl / Shift / Alt у этой клавиши.".to_string())
        } else {
            Ok(())
        }
    };
    let quoted = |s: String| if raw.trim().starts_with('"') { format!("\"{s}\"") } else { s };
    match sys {
        CodeSystem::Dik => {
            no_mods(c)?;
            Device::of(c.code).ok_or("Такой клавиши нет.")?;
            Ok(quoted(print_number(c.code, raw)))
        }
        CodeSystem::Vk => {
            no_mods(c)?;
            let vk = code_to_vk(c.code).ok_or_else(|| format!("Клавишу {} этот мод записать не может (нет кода Windows).", c.label()))?;
            Ok(quoted(print_number(vk, raw)))
        }
        CodeSystem::Name => {
            no_mods(c)?;
            // The schema's table first; else a built-in name that reads back as this key with
            // the field's device hint (`Back` would read as Backspace on a keyboard field).
            let builtin = || {
                let d = def(c.code)?;
                std::iter::once(d.1)
                    .chain(d.3.iter().copied())
                    .find(|n| parse_name(n, o.device) == Some(c.code))
                    .map(str::to_string)
            };
            let n = o
                .names
                .iter()
                .find(|(_, code)| *code == c.code)
                .map(|(n, _)| n.clone())
                .or_else(builtin)
                .ok_or_else(|| format!("Для клавиши {} нет имени.", c.label()))?;
            Ok(quoted(n))
        }
        CodeSystem::MouseIndex if !o.table.is_empty() => {
            no_mods(c)?;
            o.table
                .iter()
                .find(|e| e.code == Some(c.code))
                .map(|e| e.value.clone())
                .ok_or_else(|| format!("{} нет среди кнопок, которые понимает мод.", c.label()))
        }
        CodeSystem::MouseIndex => {
            no_mods(c)?;
            if !(MOUSE_FIRST..=MOUSE_LAST).contains(&c.code) {
                return Err("Здесь можно выбрать только кнопку мыши.".into());
            }
            Ok(quoted(print_number(c.code - MOUSE_FIRST, raw)))
        }
        CodeSystem::Enum => o
            .table
            .iter()
            .find(|e| e.code == Some(c.code) && e.mods == c.mods)
            .map(|e| e.value.clone())
            .ok_or_else(|| format!("{} нет среди значений, которые понимает мод.", c.label())),
        CodeSystem::List => {
            let vk = o.items.unwrap_or(CodeSystem::Vk) == CodeSystem::Vk;
            let item = |code: u32| -> Result<u32, String> {
                if vk {
                    code_to_vk(code).ok_or_else(|| format!("Клавишу {} этот мод записать не может (нет кода Windows).", label(code)))
                } else {
                    Ok(code)
                }
            };
            let mut parts: Vec<u32> = Vec::new();
            for (bit, code) in [(CTRL, DIK_LCTRL), (SHIFT, DIK_LSHIFT), (ALT, DIK_LALT)] {
                if c.mods & bit != 0 {
                    parts.push(item(code)?);
                }
            }
            parts.push(item(c.code)?);
            let inner = raw.trim().trim_matches('"');
            let tokens: Vec<&str> = inner.split([',', ' ', '\t', ';', '+']).collect();
            let sep = list_separator(raw);
            let nts = element_notations(&tokens, inner, parts.len(), "0");
            Ok(quoted(parts.iter().zip(&nts).map(|(n, nt)| print_in(*n, nt)).collect::<Vec<_>>().join(sep)))
        }
        CodeSystem::Combo => {
            if Device::of(c.code) != Some(Device::Keyboard) {
                return Err("Здесь можно выбрать только клавишу клавиатуры.".into());
            }
            let vk = o.items == Some(CodeSystem::Vk);
            let item = |code: u32| -> Result<u32, String> {
                if vk {
                    code_to_vk(code).ok_or_else(|| format!("Клавишу {} этот мод записать не может (нет кода Windows).", label(code)))
                } else {
                    Ok(code)
                }
            };
            let mut parts: Vec<u32> = Vec::new();
            for (bit, code) in [(CTRL, DIK_LCTRL), (SHIFT, DIK_LSHIFT), (ALT, DIK_LALT)] {
                if c.mods & bit != 0 {
                    parts.push(item(code)?);
                }
            }
            parts.push(item(c.code)?);
            // Each element keeps its own notation (`42+47` decimal, `0x2A+0x2F` hex with its
            // case and width); an empty value is written as two-digit hex (`0x2A+0x2F`, the
            // documented form of DIK combos), a VK combo as decimal.
            let inner = raw.trim().trim_matches('"');
            let tokens: Vec<&str> = inner.split('+').collect();
            let nts = element_notations(&tokens, inner, parts.len(), if vk { "0" } else { "0x00" });
            Ok(quoted(parts.iter().zip(&nts).map(|(n, nt)| print_in(*n, nt)).collect::<Vec<_>>().join("+")))
        }
        CodeSystem::Flag => Err("Это поле — признак модификатора, а не клавиша.".into()),
        CodeSystem::Game => Err("Клавиши самой игры меняются в игре: Настройки → Управление.".into()),
    }
}

fn list_separator(raw: &str) -> &'static str {
    if raw.contains(", ") {
        ", "
    } else if raw.contains(',') {
        ","
    } else if raw.contains(';') {
        ";"
    } else if raw.contains('+') {
        "+"
    } else {
        ", "
    }
}

/// Writes a modifier flag in the notation of the value it replaces (`1`/`0`, `true`/`false`…).
pub fn print_flag(on: bool, raw: &str) -> String {
    let t = raw.trim().trim_matches('"').trim();
    let pick = |a: &str, b: &str| if on { a.to_string() } else { b.to_string() };
    let s = match t.to_ascii_lowercase().as_str() {
        "true" | "false" => {
            if t.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                if t.chars().nth(1).is_some_and(|c| c.is_ascii_uppercase()) {
                    pick("TRUE", "FALSE")
                } else {
                    pick("True", "False")
                }
            } else {
                pick("true", "false")
            }
        }
        "yes" | "no" => pick("yes", "no"),
        "on" | "off" => pick("on", "off"),
        _ => pick("1", "0"),
    };
    if raw.trim().starts_with('"') { format!("\"{s}\"") } else { s }
}

// ------------------------------------------------------------------- controlmap.txt

/// The game's `Interface\Controls\PC\controlmap.txt` (and `ControlMap_Custom.txt`): events by
/// input context.
pub mod controlmap {
    use super::{Chord, DIK_LCTRL, modifier_bit, parse_int};

    /// The biggest file read (the real one is 9 446 bytes).
    pub const MAX_BYTES: usize = 1 << 20;
    /// Events at most.
    const MAX_EVENTS: usize = 10_000;

    /// One event.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Event {
        pub name: String,
        /// 0-based line.
        pub line: usize,
        /// Keyboard chords (alternatives), references resolved.
        pub keyboard: Vec<Chord>,
        /// Mouse codes (SKSE 256–265).
        pub mouse: Vec<u32>,
        /// Gamepad codes (SKSE 266–281).
        pub pad: Vec<u32>,
        /// Remappable on keyboard, mouse, gamepad.
        pub remappable: [bool; 3],
        /// `!0,Event` references of the three columns (resolved into the codes above).
        pub refs: Vec<String>,
        /// The three device columns as written.
        pub raw: [String; 3],
    }

    /// One input context (`Main Gameplay`, `Menu Mode`…).
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Context {
        pub name: String,
        pub events: Vec<Event>,
    }

    /// XInput button bitmask → SKSE code (sticks have no code).
    pub fn pad_code(mask: u32) -> Option<u32> {
        Some(match mask {
            0x0001 => 266,
            0x0002 => 267,
            0x0004 => 268,
            0x0008 => 269,
            0x0010 => 270,
            0x0020 => 271,
            0x0040 => 272,
            0x0080 => 273,
            0x0100 => 274,
            0x0200 => 275,
            0x1000 => 276,
            0x2000 => 277,
            0x4000 => 278,
            0x8000 => 279,
            0x0009 => 280,
            0x000A => 281,
            _ => return None,
        })
    }

    /// One column: codes / combos and `!0,Event` references.
    #[derive(Debug, Default)]
    struct Column {
        values: Vec<Vec<u32>>,
        refs: Vec<String>,
    }

    fn column(s: &str) -> Column {
        let mut c = Column::default();
        let mut tokens = s.split(',').map(str::trim);
        while let Some(t) = tokens.next() {
            if t.is_empty() {
                continue;
            }
            if t.starts_with('!') {
                if let Some(name) = tokens.next().filter(|n| !n.is_empty()) {
                    c.refs.push(name.to_string());
                }
                continue;
            }
            let parts: Option<Vec<u32>> = t.split('+').map(|p| parse_int(p).and_then(|n| u32::try_from(n).ok())).collect();
            if let Some(p) = parts
                && !p.is_empty()
                && !(p.len() == 1 && p.first() == Some(&0xff))
            {
                c.values.push(p);
            }
        }
        c
    }

    fn keyboard_chord(parts: &[u32]) -> Option<Chord> {
        let (&key, mods) = parts.split_last()?;
        if !(1..=255).contains(&key) {
            return None;
        }
        let mut m = 0u8;
        for &p in mods {
            let b = modifier_bit(p);
            // `0x1d+0xb7` — a non-modifier first key is kept as Ctrl (the only combos the game
            // file has are with Ctrl / Shift).
            m |= if b == 0 { modifier_bit(DIK_LCTRL) } else { b };
        }
        Some(Chord { code: key, mods: m })
    }

    /// One parsed event before references are resolved.
    struct Raw {
        ev: Event,
        cols: [Column; 3],
    }

    /// Parses the text (CRLF / LF, tabs or spaces between columns). A blank line ends a context;
    /// its name is the last comment line above its first event. Never fails.
    pub fn parse(text: &str) -> Vec<Context> {
        let text = text.trim_start_matches('\u{feff}');
        let mut contexts: Vec<(String, Vec<Raw>)> = Vec::new();
        let mut cur: Option<(String, Vec<Raw>)> = None;
        let mut pending: Option<String> = None;
        let mut count = 0usize;
        for (i, line) in text.lines().enumerate() {
            let l = line.trim();
            if l.is_empty() {
                if let Some(c) = cur.take()
                    && !c.1.is_empty()
                {
                    contexts.push(c);
                }
                continue;
            }
            if let Some(comment) = l.strip_prefix("//") {
                if cur.as_ref().is_none_or(|c| c.1.is_empty()) {
                    let n = comment.trim();
                    if !n.is_empty() {
                        pending = Some(n.to_string());
                    }
                }
                continue;
            }
            if count >= MAX_EVENTS {
                break;
            }
            // Columns are separated by tabs; the event name may hold spaces.
            let fields: Vec<&str> = l.split('\t').map(str::trim).filter(|f| !f.is_empty()).collect();
            let Some((&name, rest)) = fields.split_first() else { continue };
            let col = |k: usize| rest.get(k).copied().unwrap_or("0xff");
            let flag = |k: usize| rest.get(k).and_then(|v| parse_int(v)).is_some_and(|n| n != 0);
            let ev = Event {
                name: name.to_string(),
                line: i,
                remappable: [flag(3), flag(4), flag(5)],
                raw: [col(0).to_string(), col(1).to_string(), col(2).to_string()],
                ..Event::default()
            };
            let cols = [column(col(0)), column(col(1)), column(col(2))];
            count += 1;
            let c = cur.get_or_insert_with(|| (pending.take().unwrap_or_else(|| format!("Контекст {}", contexts.len() + 1)), Vec::new()));
            c.1.push(Raw { ev, cols });
        }
        if let Some(c) = cur.take()
            && !c.1.is_empty()
        {
            contexts.push(c);
        }
        resolve(contexts)
    }

    /// Codes of one column of an event, following `!0,Event` references (same context first,
    /// then any; at most 8 levels).
    fn codes_of(all: &[(String, Vec<Raw>)], ctx: usize, ev: usize, col: usize, depth: u8) -> Vec<Vec<u32>> {
        let Some(r) = all.get(ctx).and_then(|c| c.1.get(ev)) else { return Vec::new() };
        let Some(c) = r.cols.get(col) else { return Vec::new() };
        let mut out = c.values.clone();
        if depth >= 8 {
            return out;
        }
        for name in &c.refs {
            let local = all.get(ctx).and_then(|c| c.1.iter().position(|x| x.ev.name.eq_ignore_ascii_case(name))).map(|e| (ctx, e));
            let target = local.or_else(|| {
                all.iter()
                    .enumerate()
                    .find_map(|(ci, c)| c.1.iter().position(|x| x.ev.name.eq_ignore_ascii_case(name)).map(|e| (ci, e)))
            });
            if let Some((ci, ei)) = target
                && (ci, ei) != (ctx, ev)
            {
                for v in codes_of(all, ci, ei, col, depth + 1) {
                    if !out.contains(&v) {
                        out.push(v);
                    }
                }
            }
        }
        out
    }

    fn resolve(all: Vec<(String, Vec<Raw>)>) -> Vec<Context> {
        let mut out = Vec::with_capacity(all.len());
        for (ci, (name, events)) in all.iter().enumerate() {
            let mut ctx = Context { name: name.clone(), events: Vec::with_capacity(events.len()) };
            for (ei, r) in events.iter().enumerate() {
                let mut ev = r.ev.clone();
                for c in &r.cols {
                    for n in &c.refs {
                        if !ev.refs.contains(n) {
                            ev.refs.push(n.clone());
                        }
                    }
                }
                for v in codes_of(&all, ci, ei, 0, 0) {
                    if let Some(ch) = keyboard_chord(&v)
                        && !ev.keyboard.contains(&ch)
                    {
                        ev.keyboard.push(ch);
                    }
                }
                for v in codes_of(&all, ci, ei, 1, 0) {
                    if let [b] = v.as_slice()
                        && *b <= 9
                    {
                        let code = super::MOUSE_FIRST + b;
                        if !ev.mouse.contains(&code) {
                            ev.mouse.push(code);
                        }
                    }
                }
                for v in codes_of(&all, ci, ei, 2, 0) {
                    if let [m] = v.as_slice()
                        && let Some(code) = pad_code(*m)
                        && !ev.pad.contains(&code)
                    {
                        ev.pad.push(code);
                    }
                }
                ctx.events.push(ev);
            }
            out.push(ctx);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o() -> ValueOpts<'static> {
        ValueOpts::default()
    }

    #[test]
    fn code_tables() {
        assert_eq!(name(0x3B), "F1");
        assert_eq!(name(0x67), "F16");
        assert_eq!(name(0x76), "F24");
        assert_eq!(name(0x9C), "NumEnter");
        assert_eq!(name(256), "LMB");
        assert_eq!(name(281), "RT");
        assert!(on_keyboard(0x3B) && on_keyboard(0x56) && on_keyboard(0xD2));
        assert!(!on_keyboard(0x67) && !on_keyboard(0x54) && !on_keyboard(256));
        assert!(is_numpad(0x4F) && is_numpad(0xB5) && is_numpad(0x9C) && !is_numpad(0x02));
        assert_eq!(Device::of(255), Some(Device::Keyboard));
        assert_eq!(Device::of(264), Some(Device::Mouse));
        assert_eq!(Device::of(274), Some(Device::Gamepad));
        assert_eq!((Device::of(0), Device::of(282)), (None, None));
        // Every code is named once.
        let mut seen = std::collections::HashSet::new();
        assert!(DEFS.iter().all(|d| seen.insert(d.0)));
        // Every VK pair points at a named code; DIK → VK → DIK is the identity.
        for (vk, dik) in VK {
            assert!(def(*dik).is_some(), "vk {vk:#x}");
            assert_eq!(code_to_vk(*dik).and_then(vk_to_code), Some(*dik));
        }
        assert_eq!(vk_to_code(17), Some(DIK_LCTRL));
        assert_eq!(vk_to_code(123), Some(0x58));
        assert_eq!(vk_to_code(0x79), Some(0x44), "VK F10");
        assert_eq!(code_to_vk(0x2A), Some(0x10), "generic Shift first");
        assert_eq!(Chord { code: 0x58, mods: CTRL | SHIFT }.label(), "Ctrl+Shift+F12");
        assert_eq!(Chord::key(257).label(), "ПКМ");
        assert_eq!(Chord::key(274).label(), "Геймпад: LB");
    }

    /// The names of OStim Standalone's `Interface\scanCodes\scancode.json` (the build's own
    /// table, 1–281) agree with ours: a sample copied as constants (names only, no game data).
    #[test]
    fn agrees_with_the_published_scancode_table() {
        let sample: &[(u32, &str)] = &[
            (1, "Esc"),
            (2, "1"),
            (14, "Backspace"),
            (16, "Q"),
            (28, "Enter"),
            (29, "LCtrl"),
            (42, "LShift"),
            (56, "LAlt"),
            (57, "Space"),
            (59, "F1"),
            (68, "F10"),
            (71, "Num7"),
            (74, "Num-"),
            (78, "Num+"),
            (82, "Num0"),
            (83, "Num."),
            (87, "F11"),
            (88, "F12"),
            (156, "NumEnter"),
            (157, "RCtrl"),
            (181, "Num/"),
            (183, "PrintScreen"),
            (184, "RAlt"),
            (197, "Pause"),
            (199, "Home"),
            (200, "Up"),
            (201, "PgUp"),
            (203, "Left"),
            (205, "Right"),
            (207, "End"),
            (208, "Down"),
            (209, "PgDn"),
            (210, "Insert"),
            (211, "Delete"),
            (256, "LMB"),
            (257, "RMB"),
            (258, "MMB"),
            (264, "WheelUp"),
            (265, "WheelDown"),
            (266, "DPadUp"),
            (270, "Start"),
            (271, "Back"),
            (274, "LB"),
            (275, "RB"),
            (276, "A"),
            (279, "Y"),
            (280, "LT"),
            (281, "RT"),
        ];
        for (code, n) in sample {
            assert_eq!(name(*code), *n);
            let dev = Device::of(*code);
            assert_eq!(parse_name(n, dev), Some(*code), "{n}");
        }
    }

    #[test]
    fn parsers_per_system() {
        let un = ["0".to_string(), "-1".to_string(), String::new()];
        let u = ValueOpts { unbound: &un, ..o() };
        assert_eq!(parse_value("56", CodeSystem::Dik, &u), Parsed::Chord(Chord::key(0x38)));
        assert_eq!(parse_value("0x38", CodeSystem::Dik, &u), Parsed::Chord(Chord::key(0x38)));
        assert_eq!(parse_value("0X38", CodeSystem::Dik, &u), Parsed::Chord(Chord::key(0x38)));
        assert_eq!(parse_value("0x0", CodeSystem::Dik, &u), Parsed::Unbound);
        assert_eq!(parse_value("-1", CodeSystem::Dik, &u), Parsed::Unbound);
        assert_eq!(parse_value("", CodeSystem::Dik, &u), Parsed::Unbound);
        assert_eq!(parse_value("0x67", CodeSystem::Dik, &u), Parsed::Chord(Chord::key(0x67)));
        assert_eq!(parse_value("281", CodeSystem::Dik, &u), Parsed::Chord(Chord::key(281)));
        assert_eq!(parse_value("999", CodeSystem::Dik, &u), Parsed::Bad);
        assert_eq!(parse_value("-5", CodeSystem::Dik, &u), Parsed::Bad);
        assert_eq!(parse_value("abc", CodeSystem::Dik, &u), Parsed::Bad);
        // Without the schema's unbound list, 0 is not a key either.
        assert_eq!(parse_value("0", CodeSystem::Dik, &o()), Parsed::Bad);
        assert_eq!(parse_value("F1", CodeSystem::Name, &u), Parsed::Chord(Chord::key(0x3B)));
        assert_eq!(parse_value("End", CodeSystem::Name, &u), Parsed::Chord(Chord::key(0xCF)));
        assert_eq!(parse_value("VK_F2", CodeSystem::Name, &u), Parsed::Chord(Chord::key(0x3C)));
        let pad = ValueOpts { device: Some(Device::Gamepad), ..u.clone() };
        assert_eq!(parse_value("LB", CodeSystem::Name, &pad), Parsed::Chord(Chord::key(274)));
        assert_eq!(parse_value("A", CodeSystem::Name, &pad), Parsed::Chord(Chord::key(276)));
        assert_eq!(parse_value("A", CodeSystem::Name, &u), Parsed::Chord(Chord::key(0x1E)));
        assert_eq!(parse_value("17, 16, 123", CodeSystem::List, &u), Parsed::Chord(Chord { code: 0x58, mods: CTRL | SHIFT }));
        assert_eq!(parse_value("0x2A+0x2F", CodeSystem::Combo, &u), Parsed::Chord(Chord { code: 0x2F, mods: SHIFT }));
        assert_eq!(parse_value("0x67", CodeSystem::Combo, &u), Parsed::Chord(Chord::key(0x67)));
        assert_eq!(parse_value("0x2F+0x2A", CodeSystem::Combo, &u), Parsed::Bad, "a key before the modifier");
        assert_eq!(parse_value("1", CodeSystem::MouseIndex, &u), Parsed::Chord(Chord::key(257)));
        assert_eq!(parse_value("121", CodeSystem::Vk, &u), Parsed::Chord(Chord::key(0x44)));
        let table = [
            EnumEntry { value: "0".into(), code: None, mods: 0, game_event: None },
            EnumEntry { value: "1".into(), code: None, mods: SHIFT, game_event: None },
            EnumEntry { value: "3".into(), code: None, mods: CTRL, game_event: None },
            EnumEntry { value: "4".into(), code: None, mods: 0, game_event: Some("Jump".into()) },
        ];
        let e = ValueOpts { table: &table, ..o() };
        assert_eq!(parse_value("1", CodeSystem::Enum, &e), Parsed::Chord(Chord { code: 0, mods: SHIFT }));
        assert_eq!(parse_value("0", CodeSystem::Enum, &e), Parsed::Unbound);
        assert_eq!(parse_value("9", CodeSystem::Enum, &e), Parsed::Bad);
        assert_eq!(parse_value("4", CodeSystem::Enum, &e), Parsed::GameEvent("Jump".into()));
        // Items of another system; names that are VK numbers; a mouse table.
        let vk_combo = ValueOpts { items: Some(CodeSystem::Vk), ..u.clone() };
        assert_eq!(parse_value("16+65", CodeSystem::Combo, &vk_combo), Parsed::Chord(Chord { code: 0x1E, mods: SHIFT }));
        assert_eq!(print_value(Some(Chord { code: 0x30, mods: CTRL }), CodeSystem::Combo, "16+65", &vk_combo).unwrap(), "17+66");
        let dik_list = ValueOpts { items: Some(CodeSystem::Dik), ..u.clone() };
        assert_eq!(parse_value("29, 88", CodeSystem::List, &dik_list), Parsed::Chord(Chord { code: 0x58, mods: CTRL }));
        assert_eq!(print_value(Some(Chord { code: 0x57, mods: ALT }), CodeSystem::List, "29, 88", &dik_list).unwrap(), "56, 87");
        let nvk = ValueOpts { numeric_vk: true, ..u.clone() };
        assert_eq!(parse_value("113", CodeSystem::Name, &nvk), Parsed::Chord(Chord::key(0x3C)), "VK F2");
        assert_eq!(parse_value("113", CodeSystem::Name, &u), Parsed::Bad);
        let mt = [
            EnumEntry { value: "1".into(), code: Some(257), mods: 0, game_event: None },
            EnumEntry { value: "2".into(), code: Some(258), mods: 0, game_event: None },
        ];
        let mouse = ValueOpts { table: &mt, ..u.clone() };
        assert_eq!(parse_value("2", CodeSystem::MouseIndex, &mouse), Parsed::Chord(Chord::key(258)));
        assert_eq!(parse_value("0", CodeSystem::MouseIndex, &mouse), Parsed::Unbound);
        assert_eq!(parse_value("3", CodeSystem::MouseIndex, &mouse), Parsed::Bad);
        assert_eq!(print_value(Some(Chord::key(257)), CodeSystem::MouseIndex, "2", &mouse).unwrap(), "1");
        assert!(print_value(Some(Chord::key(256)), CodeSystem::MouseIndex, "2", &mouse).is_err());
        assert_eq!(parse_flag("true"), Some(true));
        assert_eq!(parse_flag("0"), Some(false));
        assert_eq!(parse_flag("maybe"), None);
    }

    #[test]
    fn printers_keep_the_notation() {
        let un = ["0".to_string()];
        let u = ValueOpts { unbound: &un, ..o() };
        let p = |c: u32, sys, raw: &str| print_value(Some(Chord::key(c)), sys, raw, &u).unwrap();
        assert_eq!(p(0x40, CodeSystem::Dik, "59"), "64");
        assert_eq!(p(0xC5, CodeSystem::Dik, "0xD2"), "0xC5");
        assert_eq!(p(0xC5, CodeSystem::Dik, "0xd2"), "0xc5");
        // Hex keeps its digit count, at least two digits (review finding 1).
        assert_eq!(p(0x0E, CodeSystem::Dik, "0xD2"), "0x0E");
        assert_eq!(p(0x0E, CodeSystem::Dik, "0xd2"), "0x0e");
        assert_eq!(p(0x0E, CodeSystem::Dik, "0x0"), "0x0E");
        assert_eq!(p(0xD2, CodeSystem::Dik, "0x0"), "0xD2");
        assert_eq!(p(0x0E, CodeSystem::Dik, "0x05"), "0x0E");
        assert_eq!(p(0x01, CodeSystem::Dik, "0x1D2"), "0x001");
        assert_eq!(p(0x0E, CodeSystem::Dik, "0X00D2"), "0X000E");
        assert_eq!(p(0x0E, CodeSystem::Dik, "\"59\""), "\"14\"");
        assert_eq!(p(0x3C, CodeSystem::Name, "F1"), "F2");
        assert_eq!(p(258, CodeSystem::MouseIndex, "1"), "2");
        assert_eq!(p(0x44, CodeSystem::Vk, "121"), "121");
        assert_eq!(p(0x44, CodeSystem::Vk, "0x7A"), "0x79");
        assert_eq!(
            print_value(Some(Chord { code: 0x57, mods: CTRL | ALT }), CodeSystem::List, "17, 16, 123", &u).unwrap(),
            "17, 18, 122"
        );
        assert_eq!(
            print_value(Some(Chord { code: 0x30, mods: SHIFT }), CodeSystem::Combo, "0x2A+0x2F", &u).unwrap(),
            "0x2A+0x30"
        );
        assert_eq!(print_value(Some(Chord::key(0x0E)), CodeSystem::Combo, "0x67", &u).unwrap(), "0x0E");
        assert_eq!(print_value(Some(Chord { code: 0x2F, mods: CTRL }), CodeSystem::Combo, "0x2a+0x30", &u).unwrap(), "0x1d+0x2f");
        assert_eq!(print_value(Some(Chord::key(0x2F)), CodeSystem::Combo, "", &u).unwrap(), "0x2F");
        // Each element keeps its own notation (review finding 11): decimal stays decimal,
        // a mixed value keeps each part's system, a new modifier takes the first element's.
        let combo = |c: Chord, raw: &str| print_value(Some(c), CodeSystem::Combo, raw, &u).unwrap();
        assert_eq!(combo(Chord { code: 0x30, mods: SHIFT }, "42+47"), "42+48");
        assert_eq!(combo(Chord { code: 0x2D, mods: CTRL }, "0x2A+47"), "0x1D+45");
        assert_eq!(combo(Chord { code: 0x2D, mods: CTRL }, "42+0x2f"), "29+0x2d");
        assert_eq!(combo(Chord { code: 0x2D, mods: CTRL }, "47"), "29+45");
        assert_eq!(combo(Chord::key(0x0E), "0x2A+0x2F"), "0x0E");
        assert_eq!(combo(Chord { code: 0x2D, mods: CTRL | SHIFT }, "0x2a+0x2f"), "0x1d+0x2a+0x2d");
        assert_eq!(combo(Chord { code: 0x2D, mods: SHIFT }, "\"0x2A+0x2F\""), "\"0x2A+0x2D\"");
        // A decimal list stays decimal, a hex list keeps its digits.
        let dl = ValueOpts { items: Some(CodeSystem::Dik), ..u.clone() };
        assert_eq!(print_value(Some(Chord { code: 0x0E, mods: CTRL }), CodeSystem::List, "0x1D, 0x58", &dl).unwrap(), "0x1D, 0x0E");
        assert_eq!(print_value(None, CodeSystem::Dik, "59", &u).unwrap(), "0");
        assert!(print_value(None, CodeSystem::Dik, "59", &o()).is_err(), "unbound never guessed");
        assert!(print_value(Some(Chord { code: 0x3B, mods: CTRL }), CodeSystem::Dik, "59", &u).is_err());
        assert!(print_value(Some(Chord::key(0x3B)), CodeSystem::Game, "0x3b", &u).is_err());
        assert_eq!(print_flag(true, "0"), "1");
        assert_eq!(print_flag(false, "True"), "False");
        assert_eq!(print_flag(true, "false"), "true");
        // Round trip: print → parse gives the chord back for every system that writes keys
        // (no «unbound» list here: the key «0» is a name too).
        let n = o();
        for code in all_codes().filter(|c| Device::of(*c) == Some(Device::Keyboard)) {
            for (sys, raw) in [(CodeSystem::Dik, "1"), (CodeSystem::Dik, "0x01"), (CodeSystem::Name, "F1")] {
                let s = print_value(Some(Chord::key(code)), sys, raw, &n).unwrap();
                assert_eq!(parse_value(&s, sys, &n), Parsed::Chord(Chord::key(code)), "{sys:?} {s}");
            }
            if code_to_vk(code).is_some() {
                let s = p(code, CodeSystem::Vk, "1");
                assert_eq!(parse_value(&s, CodeSystem::Vk, &n), Parsed::Chord(Chord::key(code)));
            }
        }
    }

    #[test]
    fn controlmap_columns_contexts_and_references() {
        let text = "// 1st field: User event name.\r\n// Blank lines signify the end of an input context.\r\n\r\n\
            // Main Gameplay\r\n\
            Forward\t\t\t\t0x11\t\t0xff\t0x000b\t1\t1\t0\t0x801\r\n\
            Activate\t\t\t0x12\t\t0xff\t0x1000\t1\t0\t1\t0x804\r\n\
            Hotkey1\t\t\t\t0x02,0x4f\t0xff\t0xff\t1\t0\t0\t0x8\r\n\
            Multi-Screenshot\t0x1d+0xb7,0x9d+0xb7\t0xff\t0xff\t0\t0\t0\t0x8\r\n\
            Right Attack/Block\t0xff\t0x0\t0x0009\t1\t1\t1\t0x8\r\n\
            Zoom In\t0xff\t0x8\t0xff\t0\t0\t0\t0x8\r\n\
            \r\n// Menu Mode\r\n\
            Accept\t!0,Activate\t0xff\t!0,Activate\t0\t0\t0\t0x8\r\n\
            Cancel\t0x0f,!0,Tween Menu,!0,Pause\t0xff\t0x2000\t0\t0\t0\t0x8\r\n\
            Loop\t!0,Loop\t0xff\t0xff\t0\t0\t0\t0x8\r\n\
            \r\n// Console\r\nPreviousFocus\t0x2a+0x0f,0x36+0x0f\t0xff\t0xff\t0\t0\t0\t0x8\r\n";
        let c = controlmap::parse(text);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].name, "Main Gameplay");
        assert_eq!(c[1].name, "Menu Mode");
        assert_eq!(c[2].name, "Console");
        let ev = |ci: usize, n: &str| c[ci].events.iter().find(|e| e.name == n).unwrap().clone();
        assert_eq!(ev(0, "Forward").keyboard, vec![Chord::key(0x11)]);
        assert!(ev(0, "Forward").pad.is_empty(), "a stick has no code");
        assert_eq!(ev(0, "Forward").remappable, [true, true, false]);
        assert_eq!(ev(0, "Hotkey1").keyboard, vec![Chord::key(0x02), Chord::key(0x4F)]);
        assert_eq!(ev(0, "Multi-Screenshot").keyboard, vec![Chord { code: 0xB7, mods: CTRL }]);
        assert_eq!(ev(0, "Right Attack/Block").mouse, vec![256]);
        assert_eq!(ev(0, "Right Attack/Block").pad, vec![280]);
        assert_eq!(ev(0, "Zoom In").mouse, vec![264]);
        assert_eq!(ev(1, "Accept").keyboard, vec![Chord::key(0x12)], "!0,Activate");
        assert_eq!(ev(1, "Accept").pad, vec![276]);
        assert_eq!(ev(1, "Accept").refs, vec!["Activate".to_string()]);
        // A reference to an event that does not exist, and one to itself, give nothing more.
        assert_eq!(ev(1, "Cancel").keyboard, vec![Chord::key(0x0F)]);
        assert!(ev(1, "Loop").keyboard.is_empty());
        assert_eq!(ev(2, "PreviousFocus").keyboard, vec![Chord { code: 0x0F, mods: SHIFT }]);
        assert_eq!(ev(0, "Forward").line, 4);
        // LF only, spaces in the name, no final newline.
        let c = controlmap::parse("// A\nJump\t0x39\t0xff\t0x8000\t1\t1\t1\t0x8");
        assert_eq!((c[0].events[0].keyboard.clone(), c[0].events[0].pad.clone()), (vec![Chord::key(0x39)], vec![279]));
        assert!(controlmap::parse("").is_empty());
        assert!(controlmap::parse("\u{feff}\r\n\r\n").is_empty());
    }
}
