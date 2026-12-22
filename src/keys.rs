//! The keys of a keyboard, by their place on it. What is printed on them depends on the country.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyNameTextW, GetKeyboardLayout, MAPVK_VK_TO_VSC_EX, MapVirtualKeyExW, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// A key by its number on USB keyboards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub u8);

/// The first of the eight keys that count together with another one, such as Ctrl.
const FIRST_MODIFIER: u8 = 0xe0;

/// The number, the one that Windows calls scan code, and the name in the settings file, which is what is on the key in
/// the United States. Scan codes of keys that came later start with E0.
const KEYS: &[(u8, u16, &str)] = &[
    (0x04, 0x1e, "A"),
    (0x05, 0x30, "B"),
    (0x06, 0x2e, "C"),
    (0x07, 0x20, "D"),
    (0x08, 0x12, "E"),
    (0x09, 0x21, "F"),
    (0x0a, 0x22, "G"),
    (0x0b, 0x23, "H"),
    (0x0c, 0x17, "I"),
    (0x0d, 0x24, "J"),
    (0x0e, 0x25, "K"),
    (0x0f, 0x26, "L"),
    (0x10, 0x32, "M"),
    (0x11, 0x31, "N"),
    (0x12, 0x18, "O"),
    (0x13, 0x19, "P"),
    (0x14, 0x10, "Q"),
    (0x15, 0x13, "R"),
    (0x16, 0x1f, "S"),
    (0x17, 0x14, "T"),
    (0x18, 0x16, "U"),
    (0x19, 0x2f, "V"),
    (0x1a, 0x11, "W"),
    (0x1b, 0x2d, "X"),
    (0x1c, 0x15, "Y"),
    (0x1d, 0x2c, "Z"),
    (0x1e, 0x02, "1"),
    (0x1f, 0x03, "2"),
    (0x20, 0x04, "3"),
    (0x21, 0x05, "4"),
    (0x22, 0x06, "5"),
    (0x23, 0x07, "6"),
    (0x24, 0x08, "7"),
    (0x25, 0x09, "8"),
    (0x26, 0x0a, "9"),
    (0x27, 0x0b, "0"),
    (0x28, 0x1c, "Enter"),
    (0x29, 0x01, "Esc"),
    (0x2a, 0x0e, "Backspace"),
    (0x2b, 0x0f, "Tab"),
    (0x2c, 0x39, "Space"),
    (0x2d, 0x0c, "-"),
    (0x2e, 0x0d, "="),
    (0x2f, 0x1a, "["),
    (0x30, 0x1b, "]"),
    (0x31, 0x2b, "\\"),
    (0x33, 0x27, ";"),
    (0x34, 0x28, "'"),
    (0x35, 0x29, "`"),
    (0x36, 0x33, ","),
    (0x37, 0x34, "."),
    (0x38, 0x35, "/"),
    (0x39, 0x3a, "CapsLock"),
    (0x3a, 0x3b, "F1"),
    (0x3b, 0x3c, "F2"),
    (0x3c, 0x3d, "F3"),
    (0x3d, 0x3e, "F4"),
    (0x3e, 0x3f, "F5"),
    (0x3f, 0x40, "F6"),
    (0x40, 0x41, "F7"),
    (0x41, 0x42, "F8"),
    (0x42, 0x43, "F9"),
    (0x43, 0x44, "F10"),
    (0x44, 0x57, "F11"),
    (0x45, 0x58, "F12"),
    (0x46, 0xe037, "PrintScreen"),
    (0x47, 0x46, "ScrollLock"),
    (0x48, 0xe11d, "Pause"),
    (0x49, 0xe052, "Insert"),
    (0x4a, 0xe047, "Home"),
    (0x4b, 0xe049, "PageUp"),
    (0x4c, 0xe053, "Delete"),
    (0x4d, 0xe04f, "End"),
    (0x4e, 0xe051, "PageDown"),
    (0x4f, 0xe04d, "Right"),
    (0x50, 0xe04b, "Left"),
    (0x51, 0xe050, "Down"),
    (0x52, 0xe048, "Up"),
    (0x53, 0xe045, "NumLock"),
    (0x54, 0xe035, "NumDivide"),
    (0x55, 0x37, "NumMultiply"),
    (0x56, 0x4a, "NumMinus"),
    (0x57, 0x4e, "NumPlus"),
    (0x58, 0xe01c, "NumEnter"),
    (0x59, 0x4f, "Num1"),
    (0x5a, 0x50, "Num2"),
    (0x5b, 0x51, "Num3"),
    (0x5c, 0x4b, "Num4"),
    (0x5d, 0x4c, "Num5"),
    (0x5e, 0x4d, "Num6"),
    (0x5f, 0x47, "Num7"),
    (0x60, 0x48, "Num8"),
    (0x61, 0x49, "Num9"),
    (0x62, 0x52, "Num0"),
    (0x63, 0x53, "NumDot"),
    (0x64, 0x56, "<"),
    (0x65, 0xe05d, "Menu"),
    (0x68, 0x64, "F13"),
    (0x69, 0x65, "F14"),
    (0x6a, 0x66, "F15"),
    (0x6b, 0x67, "F16"),
    (0x6c, 0x68, "F17"),
    (0x6d, 0x69, "F18"),
    (0x6e, 0x6a, "F19"),
    (0x6f, 0x6b, "F20"),
    (0x70, 0x6c, "F21"),
    (0x71, 0x6d, "F22"),
    (0x72, 0x6e, "F23"),
    (0x73, 0x76, "F24"),
    (0xe0, 0x1d, "Ctrl"),
    (0xe1, 0x2a, "Shift"),
    (0xe2, 0x38, "Alt"),
    (0xe3, 0xe05b, "Win"),
    (0xe4, 0xe01d, "RCtrl"),
    (0xe5, 0x36, "RShift"),
    (0xe6, 0xe038, "AltGr"),
    (0xe7, 0xe05c, "RWin"),
];

impl Key {
    pub const TAB: Self = Self(0x2b);
    pub const CTRL: Self = Self(0xe0);
    pub const ALT: Self = Self(0xe2);
    pub const SHIFT: Self = Self(0xe1);

    pub fn all() -> impl Iterator<Item = Self> {
        KEYS.iter().map(|(number, ..)| Self(*number))
    }

    fn entry(self) -> Option<&'static (u8, u16, &'static str)> {
        KEYS.iter().find(|(number, ..)| *number == self.0)
    }

    pub fn scan_code(self) -> u16 {
        self.entry().map_or(0, |(_, code, _)| *code)
    }

    pub fn from_scan_code(code: u16) -> Option<Self> {
        KEYS.iter().find(|(_, other, _)| *other == code).map(|(number, ..)| Self(*number))
    }

    /// What the settings file calls it.
    pub fn name(self) -> &'static str {
        self.entry().map_or("?", |(.., name)| name)
    }

    /// The bit that stands for it, if it is one of the eight keys that count together with another.
    pub fn modifier(self) -> Option<u8> {
        self.0.checked_sub(FIRST_MODIFIER).filter(|bit| *bit < 8).map(|bit| 1 << bit)
    }

    /// The key that types this letter on the keyboard in use. They are not in the same place everywhere.
    pub fn typing(letter: char) -> Option<Self> {
        let mut unit = [0; 1];
        let unit = *letter.encode_utf16(&mut unit).first()?;
        unsafe {
            let layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None));
            let key = VkKeyScanExW(unit, layout);
            let code =
                if key == -1 { 0 } else { MapVirtualKeyExW(key as u32 & 0xff, MAPVK_VK_TO_VSC_EX, Some(layout)) };
            Self::from_scan_code(code as u16)
        }
    }

    /// What is on the key, in the language of the keyboard in use.
    pub fn label(self) -> String {
        // Windows says "Right" for two of them, and nothing useful for others.
        let own =
            ["Pause", "NumLock", "PrintScreen", "Win", "RWin", "AltGr", "RCtrl", "RShift", "Ctrl", "Shift", "Alt"];
        let name = self.name();
        if own.contains(&name) || name.starts_with("Num") {
            return name.to_owned();
        }
        let code = i32::from(self.scan_code());
        let place = (code & 0xff) << 16 | i32::from(code > 0xff) << 24;
        let mut text = [0; 32];
        let length = unsafe { GetKeyNameTextW(place, &mut text) };
        let label = String::from_utf16_lossy(&text[..length.max(0) as usize]);
        match label.trim() {
            "" => name.to_owned(),
            // Windows writes most of them in capitals only.
            long if long.chars().count() > 3 && long.chars().all(|letter| !letter.is_lowercase()) => {
                let mut letters = long.chars();
                letters.next().into_iter().chain(letters.flat_map(char::to_lowercase)).collect()
            }
            label => label.to_owned(),
        }
    }
}

impl FromStr for Key {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        let key = KEYS.iter().find(|(.., other)| other.eq_ignore_ascii_case(name.trim()));
        key.map(|(number, ..)| Self(*number)).ok_or_else(|| format!("there is no key \"{name}\""))
    }
}

/// Keys that are pressed together, such as Ctrl+Shift+A. There may also be only one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Keys {
    /// One bit for each of the eight keys such as Ctrl.
    pub modifiers: u8,
    pub key: Option<Key>,
}

impl Keys {
    pub const fn new(modifiers: u8, key: u8) -> Self {
        Self { modifiers, key: Some(Key(key)) }
    }

    /// In the order in which they are pressed.
    pub fn each(self) -> impl Iterator<Item = Key> {
        let modifiers = (0..8).filter(move |bit| self.modifiers & (1 << bit) != 0);
        modifiers.map(|bit| Key(FIRST_MODIFIER + bit)).chain(self.key)
    }

    fn join(self, name: impl Fn(Key) -> String) -> String {
        self.each().map(name).collect::<Vec<_>>().join("+")
    }

    /// For people, in the language of their keyboard.
    pub fn label(self) -> String {
        self.join(Key::label)
    }
}

impl fmt::Display for Keys {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.join(|key| key.name().to_owned()))
    }
}

impl FromStr for Keys {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut keys = Self::default();
        for name in text.split('+') {
            let key: Key = name.parse()?;
            match key.modifier() {
                Some(bit) => keys.modifiers |= bit,
                None if keys.key.is_none() => keys.key = Some(key),
                None => return Err(format!("\"{text}\" has more than one key besides those such as Ctrl")),
            }
        }
        Ok(keys)
    }
}

impl TryFrom<String> for Keys {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Keys> for String {
    fn from(keys: Keys) -> Self {
        keys.to_string()
    }
}
