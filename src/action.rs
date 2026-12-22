//! What a button of a mouse can do.
//!
//! Most of it the mouse does by itself, once it was told. The rest needs the PC: then the button sends a key that means
//! nothing to Windows, and the running program does what is asked for (see [`crate::host`]).

use serde::{Deserialize, Serialize};

use crate::devices::{Button, Usual};
use crate::keys::{Key, Keys};
use crate::razer::Function;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Action {
    /// Nothing.
    Off,
    Click(Click),
    /// Clicks again and again while it is held.
    TurboClick {
        button: Click,
        per_second: u8,
    },
    Key(Keys),
    TurboKey {
        keys: Keys,
        per_second: u8,
    },
    Media(Media),
    Windows(Shortcut),
    Dpi(Dpi),
    /// While it is held, all buttons do what is set for the second layer.
    Hypershift,
    Macro {
        name: String,
        #[serde(default)]
        play: Play,
    },
    Profile(Switch),
    /// Opens a program, a file, a folder or a website.
    Open {
        file: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        arguments: String,
    },
    /// Types a text.
    Text(String),
    Sound(Sound),
}

choices! {
    Click {
        #[default]
        Left = "Left click",
        Right = "Right click",
        Wheel = "Wheel click",
        Double = "Double click",
        Back = "Back",
        Forward = "Forward",
        ScrollUp = "Scroll up",
        ScrollDown = "Scroll down",
        ScrollLeft = "Scroll left",
        ScrollRight = "Scroll right",
    }
}

impl Click {
    /// Its number in the messages. A double click is a function of its own.
    fn code(self) -> Option<u8> {
        Some(match self {
            Self::Left => 1,
            Self::Right => 2,
            Self::Wheel => 3,
            Self::Back => 4,
            Self::Forward => 5,
            Self::ScrollUp => 9,
            Self::ScrollDown => 10,
            Self::ScrollLeft => 104,
            Self::ScrollRight => 105,
            Self::Double => return None,
        })
    }
}

choices! {
    Media {
        #[default]
        PlayPause = "Play or pause",
        Next = "Next track",
        Previous = "Previous track",
        Stop = "Stop",
        VolumeUp = "Volume up",
        VolumeDown = "Volume down",
        Mute = "Mute",
        BrightnessUp = "Screen brighter",
        BrightnessDown = "Screen darker",
        Calculator = "Calculator",
        Mail = "Mail",
        ThisPc = "This PC",
        BrowserHome = "Browser: home page",
        BrowserBack = "Browser: back",
        BrowserForward = "Browser: forward",
        Refresh = "Browser: refresh",
        Search = "Browser: search",
    }
}

impl Media {
    /// Its number among the media keys of USB keyboards.
    pub fn code(self) -> u16 {
        match self {
            Self::PlayPause => 0xcd,
            Self::Next => 0xb5,
            Self::Previous => 0xb6,
            Self::Stop => 0xb7,
            Self::VolumeUp => 0xe9,
            Self::VolumeDown => 0xea,
            Self::Mute => 0xe2,
            Self::BrightnessUp => 0x6f,
            Self::BrightnessDown => 0x70,
            Self::Calculator => 0x192,
            Self::Mail => 0x18a,
            Self::ThisPc => 0x194,
            Self::BrowserHome => 0x223,
            Self::BrowserBack => 0x224,
            Self::BrowserForward => 0x225,
            Self::Refresh => 0x227,
            Self::Search => 0x221,
        }
    }
}

choices! {
    Shortcut {
        /// Held as long as the button, so that a click goes back to the last window.
        #[default]
        SwitchApps = "Switch apps",
        NextApp = "Next app in the list",
        PreviousApp = "Previous app in the list",
        AllWindows = "All open windows",
        ShowDesktop = "Show the desktop",
        CloseApp = "Close the app",
        Copy = "Copy",
        Cut = "Cut",
        Paste = "Paste",
        Undo = "Undo",
        Redo = "Redo",
        SelectAll = "Select all",
        Screenshot = "Screenshot of a part",
        Explorer = "File Explorer",
        Settings = "Windows Settings",
        TaskManager = "Task Manager",
        Lock = "Lock the PC",
        /// The next three are for what is in the window.
        LargerPage = "Zoom in",
        SmallerPage = "Zoom out",
        UsualPage = "Usual zoom",
        ZoomIn = "Magnifier: larger",
        ZoomOut = "Magnifier: smaller",
        NextTab = "Next tab",
        PreviousTab = "Previous tab",
        JumpForward = "Jump forward in a film",
        JumpBack = "Jump back in a film",
        Project = "Choose the screens to use",
        GameBar = "Game Bar",
    }
}

const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;
const WIN: u8 = 8;

impl Shortcut {
    /// The keys for it, except where that is not all there is to do.
    pub fn keys(self) -> Option<Keys> {
        // Windows goes by the letter and not by its place on the keyboard.
        let letter = |modifiers, letter, usual| Keys { modifiers, key: Some(Key::typing(letter).unwrap_or(usual)) };
        Some(match self {
            // These hold a key for longer, or need the wheel.
            Self::NextApp | Self::PreviousApp | Self::LargerPage | Self::SmallerPage => return None,
            Self::SwitchApps => Keys { modifiers: ALT, key: Some(Key::TAB) },
            Self::AllWindows => Keys { modifiers: WIN, key: Some(Key::TAB) },
            Self::ShowDesktop => letter(WIN, 'd', Key(0x07)),
            Self::CloseApp => Keys::new(ALT, 0x3d),
            Self::Copy => letter(CTRL, 'c', Key(0x06)),
            Self::Cut => letter(CTRL, 'x', Key(0x1b)),
            Self::Paste => letter(CTRL, 'v', Key(0x19)),
            Self::Undo => letter(CTRL, 'z', Key(0x1d)),
            Self::Redo => letter(CTRL, 'y', Key(0x1c)),
            Self::SelectAll => letter(CTRL, 'a', Key(0x04)),
            Self::Screenshot => letter(WIN | SHIFT, 's', Key(0x16)),
            Self::Explorer => letter(WIN, 'e', Key(0x08)),
            Self::Settings => letter(WIN, 'i', Key(0x0c)),
            Self::TaskManager => Keys::new(CTRL | SHIFT, 0x29),
            Self::Lock => letter(WIN, 'l', Key(0x0f)),
            Self::UsualPage => Keys::new(CTRL, 0x27),
            Self::NextTab => Keys { modifiers: CTRL, key: Some(Key::TAB) },
            Self::PreviousTab => Keys { modifiers: CTRL | SHIFT, key: Some(Key::TAB) },
            Self::JumpForward => Keys::new(SHIFT, 0x4f),
            Self::JumpBack => Keys::new(SHIFT, 0x50),
            Self::Project => letter(WIN, 'p', Key(0x13)),
            Self::ZoomIn => Keys::new(WIN, 0x57),
            Self::ZoomOut => Keys::new(WIN, 0x56),
            Self::GameBar => letter(WIN, 'g', Key(0x0a)),
        })
    }
}

/// What to do with the sensitivity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Dpi {
    Up,
    Down,
    /// After the last step comes the first one.
    CycleUp,
    CycleDown,
    /// The step with this number, from 1.
    Stage(u8),
    /// This sensitivity while the button is held.
    Clutch(u16),
    /// While the button is held, the wheel changes the step in use.
    Wheel,
}

/// How a macro is played.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Play {
    #[default]
    Once,
    Times(u16),
    WhileHeld,
    /// The first press starts it, and the next one stops it.
    Toggle,
    /// Each press plays the next key of it.
    Sequence,
}

/// Which profile to go to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Switch {
    Next,
    Previous,
    To(String),
}

choices! {
    /// These are about the headset and the microphone.
    Sound {
        #[default]
        MuteMicrophone = "Mute the microphone",
        MuteAll = "Mute sound and microphone",
        MicrophoneUp = "Microphone louder",
        MicrophoneDown = "Microphone quieter",
        Surround = "Surround on or off",
        NextMode = "Next surround mode",
        Sidetone = "Own voice on or off",
    }
}

/// Who does what a button is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doer {
    Mouse(Function),
    Computer,
}

impl Action {
    pub fn doer(&self) -> Doer {
        Doer::Mouse(match self {
            Self::Off => Function::OFF,
            Self::Click(click) => match click.code() {
                Some(code) => Function::click(code),
                None => Function::new(11, &[1]),
            },
            Self::TurboClick { button, per_second } => match button.code() {
                Some(code) => Function::turbo_click(code, *per_second),
                None => Function::turbo_click(1, *per_second),
            },
            Self::Key(keys) => Function::keys(keys.modifiers, number(*keys)),
            Self::TurboKey { keys, per_second } => Function::turbo_keys(keys.modifiers, number(*keys), *per_second),
            Self::Media(media) => Function::media(media.code()),
            Self::Windows(shortcut) => match shortcut.keys() {
                Some(keys) => Function::keys(keys.modifiers, number(keys)),
                None => return Doer::Computer,
            },
            Self::Dpi(dpi) => match dpi {
                Dpi::Up => Function::new(6, &[1]),
                Dpi::Down => Function::new(6, &[2]),
                Dpi::Stage(stage) => Function::new(6, &[3, *stage]),
                Dpi::Clutch(dpi) => {
                    let [high, low] = dpi.to_be_bytes();
                    Function::new(6, &[5, high, low, high, low])
                }
                Dpi::CycleUp => Function::new(6, &[6]),
                Dpi::CycleDown => Function::new(6, &[7]),
                Dpi::Wheel => return Doer::Computer,
            },
            Self::Hypershift => Function::new(12, &[1]),
            Self::Macro { .. } | Self::Profile(_) | Self::Open { .. } | Self::Text(_) | Self::Sound(_) => {
                return Doer::Computer;
            }
        })
    }

    /// What a mouse does already, if this program has a name for it.
    pub fn of(function: Function) -> Option<Self> {
        let [a, b, c, d, _] = function.data;
        let click = |code: u8| Click::ALL.iter().copied().find(|click| click.code() == Some(code));
        let keys = |modifiers, key| Keys { modifiers, key: Some(Key(key)).filter(|key| key.0 != 0) };
        let per_second = |high, low| (1000 / u16::from_be_bytes([high, low]).max(1)).clamp(1, 50) as u8;
        Some(match function.kind {
            0 => Self::Off,
            1 => Self::Click(click(a)?),
            2 => Self::Key(keys(a, b)),
            6 => Self::Dpi(match a {
                1 => Dpi::Up,
                2 => Dpi::Down,
                3 => Dpi::Stage(b),
                5 => Dpi::Clutch(u16::from_be_bytes([b, c])),
                6 => Dpi::CycleUp,
                7 => Dpi::CycleDown,
                _ => return None,
            }),
            10 => {
                let code = u16::from_be_bytes([a, b]);
                Self::Media(Media::ALL.iter().copied().find(|media| media.code() == code)?)
            }
            11 => Self::Click(Click::Double),
            12 => Self::Hypershift,
            13 => Self::TurboKey { keys: keys(a, b), per_second: per_second(c, d) },
            14 => Self::TurboClick { button: click(a)?, per_second: per_second(b, c) },
            _ => return None,
        })
    }

    /// What the settings window calls it.
    pub fn label(&self) -> String {
        match self {
            Self::Off => "Off".into(),
            Self::Click(click) => click.label().into(),
            Self::TurboClick { button, per_second } => format!("{}, {per_second} per second", button.label()),
            Self::Key(keys) | Self::TurboKey { keys, .. } if *keys == Keys::default() => "No key yet".into(),
            Self::Key(keys) => keys.label(),
            Self::TurboKey { keys, per_second } => format!("{}, {per_second} per second", keys.label()),
            Self::Media(media) => media.label().into(),
            Self::Windows(shortcut) => shortcut.label().into(),
            Self::Dpi(dpi) => match dpi {
                Dpi::Up => "Sensitivity up".into(),
                Dpi::Down => "Sensitivity down".into(),
                Dpi::CycleUp => "Next sensitivity".into(),
                Dpi::CycleDown => "Previous sensitivity".into(),
                Dpi::Stage(stage) => format!("Sensitivity step {stage}"),
                Dpi::Clutch(dpi) => format!("{dpi} DPI while held"),
                Dpi::Wheel => "Sensitivity with the wheel".into(),
            },
            Self::Hypershift => "Hypershift".into(),
            Self::Macro { name, .. } if name.is_empty() => "Macro".into(),
            Self::Macro { name, .. } => format!("Macro: {name}"),
            Self::Profile(Switch::Next) => "Next profile".into(),
            Self::Profile(Switch::Previous) => "Previous profile".into(),
            Self::Profile(Switch::To(name)) => format!("Profile: {name}"),
            Self::Open { file, .. } => {
                format!("Open {}", file.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default())
            }
            Self::Text(text) => format!("Type \"{text}\""),
            Self::Sound(sound) => sound.label().into(),
        }
    }
}

fn number(keys: Keys) -> u8 {
    keys.key.map_or(0, |key| key.0)
}

impl Button {
    /// What it does when nothing else was chosen.
    pub fn usual(&self) -> Action {
        match self.usual {
            Usual::Click(click) => Action::Click(click),
            Usual::CycleDpi => Action::Dpi(Dpi::CycleUp),
        }
    }
}
