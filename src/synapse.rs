//! Takes over what was set up in Synapse, so that nobody has to start from nothing.
//!
//! Synapse keeps the settings of each device as JSON, in the database for its web pages. Its macros are elsewhere and
//! in another form. They are not taken over, except for their names.

use std::path::PathBuf;

use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::core::Owned;

use crate::action::{Action, Click, Dpi, Media, Play, Shortcut, Sound as SoundAction, Switch};
use crate::devices::{HEADSETS, MICE, MouseModel};
use crate::json::Json;
use crate::keys::{Key, Keys};
use crate::leveldb::{self, Entries};
use crate::macros::Macro;
use crate::settings::{
    Bands, Headset, HeadsetProfile, Level, Mouse, MouseProfile, Settings, Sound, SoundEqualizer, VoiceEqualizer,
};

/// Whether Synapse is running. Then it keeps changing the same devices.
pub fn is_running() -> bool {
    // It does that without a window too.
    is_program_running("RazerAppEngine.exe")
}

fn is_program_running(name: &str) -> bool {
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let list = Owned::new(list);
        let mut found = Process32FirstW(*list, &mut entry);
        while found.is_ok() {
            let length = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..length]).eq_ignore_ascii_case(name) {
                return true;
            }
            found = Process32NextW(*list, &mut entry);
        }
    }
    false
}

fn folder() -> Option<PathBuf> {
    let data = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(data.join(r"Razer\RazerAppEngine\User Data\Default\Local Storage\leveldb"))
}

/// What Synapse knows about the devices that this program knows too.
pub fn settings() -> Option<Settings> {
    read(&leveldb::read(&folder()?).ok()?)
}

pub fn read(entries: &Entries) -> Option<Settings> {
    let mut settings = Settings::default();
    for model in MICE {
        if let Some(saved) = find(entries, model.synapse) {
            let mouse = mouse(&saved, model, &mut settings.macros);
            settings.mice.insert(model.id.into(), mouse);
        }
    }
    for model in HEADSETS {
        if let Some(saved) = find(entries, model.synapse) {
            settings.headsets.insert(model.id.into(), headset(&saved));
        }
    }
    (settings != Settings::default()).then_some(settings)
}

/// The settings of the device with this number.
fn find(entries: &Entries, product: u16) -> Option<Json> {
    let name = format!("synapse_{product}");
    let (_, content) = entries.iter().find(|(key, _)| key.ends_with(name.as_bytes()))?;
    // The first byte says how it is written.
    let (kind, text) = content.split_first()?;
    let text = if *kind == 0 {
        let units = text.as_chunks::<2>().0.iter().map(|unit| u16::from_le_bytes(*unit));
        String::from_utf16_lossy(&units.collect::<Vec<_>>())
    } else {
        text.iter().map(|byte| char::from(*byte)).collect()
    };
    Json::read(&text)
}

/// The profiles, and the name of the one in use. Names that come twice get a number, because buttons go by them.
fn profiles<P>(saved: &Json, read: impl Fn(&Json, String) -> P) -> (Vec<P>, String) {
    let (mut profiles, mut names, mut chosen) = (Vec::new(), Vec::<String>::new(), String::new());
    for profile in saved.get("profiles").list() {
        let given = profile.get("name").text().unwrap_or("Default").trim();
        let mut name = given.to_owned();
        for number in 2.. {
            if !names.contains(&name) {
                break;
            }
            name = format!("{given} {number}");
        }
        if chosen.is_empty() || profile.get("guid") == saved.get("activeProfile") {
            chosen.clone_from(&name);
        }
        names.push(name.clone());
        profiles.push(read(profile, name));
    }
    (profiles, chosen)
}

fn mouse(saved: &Json, model: &MouseModel, macros: &mut Vec<Macro>) -> Mouse {
    let guids = saved.get("profiles").list();
    let name_of = |guid: &Json| {
        let profile = guids.iter().find(|profile| profile.get("guid") == guid)?;
        Some(profile.get("name").text()?.trim().to_owned())
    };
    let (profiles, profile) = profiles(saved, |saved, name| {
        let mut profile = MouseProfile { name, ..Default::default() };
        // Wireless ones can have another one with a cable, for which this mouse has no place.
        let polling = saved.get("pollingRateWireless").number().filter(|_| model.wireless);
        if let Some(polling) = polling.or_else(|| saved.get("pollingRate").number()) {
            profile.polling = polling as u16;
        }
        let stages = saved.get("dpiStages");
        let is_used = |stage: &&Json| *stage.get("visible") != Json::Bool(false);
        let dpi = stages.get("stages").list().iter().filter(is_used);
        let dpi: Vec<u16> = dpi.filter_map(|stage| Some(stage.get("x").number()? as u16)).collect();
        if !dpi.is_empty() {
            // Synapse counts from 0 in some places and from 1 in others. Here it is from 1.
            (profile.dpi, profile.stage) = (dpi, stages.get("active").number().unwrap_or(1.0) as u8);
        }
        for mapping in saved.get("mappings").list() {
            let id = mapping.get("inputID").text().unwrap_or_default();
            let Some(button) = model.buttons.iter().find(|button| button.synapse == id) else { continue };
            let Some(action) = action(mapping, name_of) else { continue };
            let layer =
                if mapping.get("isHyperShift").is_true() { &mut profile.hypershift } else { &mut profile.buttons };
            if action != button.usual() {
                layer.insert(button.id.into(), action);
            }
        }
        profile
    });
    for profile in &profiles {
        for action in profile.buttons.values().chain(profile.hypershift.values()) {
            if let Action::Macro { name, .. } = action
                && !macros.iter().any(|known| known.name == *name)
            {
                macros.push(Macro { name: name.clone(), steps: Vec::new() });
            }
        }
    }
    Mouse { profile, profiles, ..Default::default() }
}

/// What a button does. Things that this program does not have are left out, and then the button does what it usually
/// does.
fn action(mapping: &Json, profile_name: impl Fn(&Json) -> Option<String>) -> Option<Action> {
    let kind = mapping.get("outputType").text()?;
    let details = mapping.get(kind);
    let turbo = details.get("turboMode");
    let per_second = || {
        let speed = turbo.get("keysPerSecond").number().unwrap_or(7.0);
        turbo.get("isTurbo").is_true().then_some(speed.clamp(1.0, 50.0) as u8)
    };
    Some(match kind {
        "disableGroup" => Action::Off,
        "hyperShiftGroup" => Action::Hypershift,
        "mouseGroup" => {
            let button = match details.get("mouseAssignment").text()? {
                "Click" => Click::Left,
                "Menu" => Click::Right,
                "ScrollButton" => Click::Wheel,
                "DoubleClick" => Click::Double,
                "Previous" => Click::Back,
                "Next" => Click::Forward,
                "ScrollUp" | "RepeatScrollUp" => Click::ScrollUp,
                "ScrollDown" | "RepeatScrollDown" => Click::ScrollDown,
                "ScrollLeft" => Click::ScrollLeft,
                "ScrollRight" => Click::ScrollRight,
                _ => return None,
            };
            match per_second() {
                Some(per_second) if button != Click::Double => Action::TurboClick { button, per_second },
                _ => Action::Click(button),
            }
        }
        "keyboardGroup" => {
            let keys = keys(details)?;
            per_second().map_or(Action::Key(keys), |per_second| Action::TurboKey { keys, per_second })
        }
        "sensitivityGroup" => Action::Dpi(match details.get("sensitivityAssignment").text()? {
            "DPI_Up" => Dpi::Up,
            "DPI_Down" => Dpi::Down,
            "DPI_CycleUp" => Dpi::CycleUp,
            "DPI_CycleDown" => Dpi::CycleDown,
            "DPI_Clutch" => Dpi::Clutch(details.get("x").number()? as u16),
            "DPI_OnTheFly" => Dpi::Wheel,
            _ => return None,
        }),
        "macroGroup" => Action::Macro {
            name: details.get("name").text()?.to_owned(),
            play: match details.get("macroPlaybackOption").text().unwrap_or_default() {
                "NTimes" => Play::Times(details.get("repeatCount").number().unwrap_or(2.0) as u16),
                "ContinuousHeld" => Play::WhileHeld,
                "ContinuousToggle" => Play::Toggle,
                "Sequence" => Play::Sequence,
                _ => Play::Once,
            },
        },
        "profileNavigationGroup" => Action::Profile(match details.get("profileNavigationAssignment").text()? {
            "NextProfile" | "CycleUp" => Switch::Next,
            "PreviousProfile" | "CycleDown" => Switch::Previous,
            _ => Switch::To(profile_name(details.get("guid"))?),
        }),
        "launchGroup" => open(details.get("path").text().or_else(|| details.get("url").text())?),
        "textBlockGroup" => Action::Text(details.get("text").text()?.to_owned()),
        "multimediaGroup" => named(details.get("multimediaAssignment").text()?)?,
        "win8ShortcutsGroup" => named(details.get("windowsShortcutAssignment").text()?)?,
        _ => return None,
    })
}

fn open(file: &str) -> Action {
    Action::Open { file: file.into(), arguments: String::new() }
}

/// One of the things that Synapse has a name for.
fn named(name: &str) -> Option<Action> {
    let shortcut = match name {
        "MuteMic" => return Some(Action::Sound(SoundAction::MuteMicrophone)),
        "MuteAll" => return Some(Action::Sound(SoundAction::MuteAll)),
        "MicVolumeUp" => return Some(Action::Sound(SoundAction::MicrophoneUp)),
        "MicVolumeDown" => return Some(Action::Sound(SoundAction::MicrophoneDown)),

        "VolumeUp" => return Some(Action::Media(Media::VolumeUp)),
        "VolumeDown" => return Some(Action::Media(Media::VolumeDown)),
        "MuteVolume" => return Some(Action::Media(Media::Mute)),
        "Play" => return Some(Action::Media(Media::PlayPause)),
        "PrevTrack" => return Some(Action::Media(Media::Previous)),
        "NextTrack" => return Some(Action::Media(Media::Next)),
        "Calculator" => return Some(Action::Media(Media::Calculator)),
        "Mail" => return Some(Action::Media(Media::Mail)),
        "ThisPC" => return Some(Action::Media(Media::ThisPc)),
        "Refresh" => return Some(Action::Media(Media::Refresh)),
        "DisplayBrightnessUp" => return Some(Action::Media(Media::BrightnessUp)),
        "DisplayBrightnessDown" => return Some(Action::Media(Media::BrightnessDown)),

        "MSPaint" => return Some(open("mspaint")),
        "Notepad" => return Some(open("notepad")),
        "Snipping_Tool" => return Some(open("snippingtool")),
        "MSCopilot" => return Some(open("ms-copilot:")),
        "User_Directory" => return Some(open("%USERPROFILE%")),

        "SwitchApps" => Shortcut::SwitchApps,
        "SwitchAppRight" => Shortcut::NextApp,
        "SwitchAppLeft" => Shortcut::PreviousApp,
        "CycleApps" => Shortcut::AllWindows,
        "ShowDesktop" => Shortcut::ShowDesktop,
        "CloseApp" => Shortcut::CloseApp,
        "Cut" => Shortcut::Cut,
        "Copy" => Shortcut::Copy,
        "Paste" => Shortcut::Paste,
        "Screenshot" => Shortcut::Screenshot,
        "LaunchTaskManager" => Shortcut::TaskManager,
        "File_Explorer" => Shortcut::Explorer,
        "PowerUserMenu" => Shortcut::Settings,
        "LockComputer" => Shortcut::Lock,
        "OfficeZoomIn" => Shortcut::LargerPage,
        "OfficeZoomOut" => Shortcut::SmallerPage,
        "OfficeZoomReset" => Shortcut::UsualPage,
        "WindowsZoomIn" => Shortcut::ZoomIn,
        "WindowsZoomOut" => Shortcut::ZoomOut,
        "NextBrowserTab" => Shortcut::NextTab,
        "PreviousBrowserTab" => Shortcut::PreviousTab,
        "TrackJoggingForward" => Shortcut::JumpForward,
        "TrackJoggingBackward" => Shortcut::JumpBack,
        "ProjectionSettings" => Shortcut::Project,
        "XboxGameBar" => Shortcut::GameBar,
        _ => return None,
    };
    Some(Action::Windows(shortcut))
}

/// What Synapse calls the keys from Enter on, in the order of their numbers.
const KEYS: [&str; 76] = [
    "ENTER",
    "ESC",
    "BACKSPACE",
    "TAB",
    "SPACEBAR",
    "HYPEN",
    "EQUAL",
    "OPEN_SQUARE_BRACKET",
    "CLOSE_SQUARE_BRACKET",
    "BACKSLASH",
    "NON_US_POUND",
    "SEMICOLON",
    "APOSTROPHE",
    "TILDE",
    "COMMA",
    "PERIOD",
    "SLASH",
    "CAPS_LOCK",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "PRINT_SCREEN",
    "SCROLL_LOCK",
    "PAUSE",
    "INSERT",
    "HOME",
    "PAGE_UP",
    "DELETE",
    "END",
    "PAGE_DOWN",
    "RIGHT_ARROW",
    "LEFT_ARROW",
    "DOWN_ARROW",
    "UP_ARROW",
    "NUMPAD_NUM_LOCK",
    "NUMPAD_SLASH",
    "NUMPAD_ASTERISK",
    "NUMPAD_DASH",
    "NUMPAD_PLUS",
    "NUMPAD_ENTER",
    "NUMPAD_1",
    "NUMPAD_2",
    "NUMPAD_3",
    "NUMPAD_4",
    "NUMPAD_5",
    "NUMPAD_6",
    "NUMPAD_7",
    "NUMPAD_8",
    "NUMPAD_9",
    "NUMPAD_0",
    "NUMPAD_PERIOD",
    "NON_US_BACKSLASH",
    "APPLICATION",
    "POWER",
    "NUMPAD_EQUAL",
    "F13",
    "F14",
    "F15",
    "F16",
    "F17",
    "F18",
    "F19",
    "F20",
    "F21",
    "F22",
    "F23",
    "F24",
];
const MODIFIERS: [&str; 8] =
    ["LEFT_CTRL", "LEFT_SHIFT", "LEFT_ALT", "LEFT_GUI", "RIGHT_CTRL", "RIGHT_SHIFT", "RIGHT_ALT", "RIGHT_GUI"];

/// A key by a name such as `KEY_A`.
fn key(name: &str) -> Option<Key> {
    let name = name.strip_prefix("KEY_")?;
    let place = |names: &[&str], first: u8| Some(first + names.iter().position(|other| *other == name)? as u8);
    let number = match name.as_bytes() {
        [letter @ b'A'..=b'Z'] => letter - b'A' + 0x04,
        [digit @ b'1'..=b'9'] => digit - b'1' + 0x1e,
        b"0" => 0x27,
        _ => place(&KEYS, 0x28).or_else(|| place(&MODIFIERS, 0xe0))?,
    };
    // This program does not know all of them, such as the one that switches the PC off.
    Key::all().find(|key| key.0 == number)
}

fn keys(details: &Json) -> Option<Keys> {
    let mut keys = Keys::default();
    let main = key(details.get("key").text()?)?;
    let held = details.get("modifiers").list().iter().filter_map(|one| key(one.text()?));
    for key in std::iter::once(main).chain(held) {
        match key.modifier() {
            Some(bit) => keys.modifiers |= bit,
            None => keys.key = Some(key),
        }
    }
    Some(keys)
}

fn headset(saved: &Json) -> Headset {
    let (profiles, profile) = profiles(saved, |saved, name| {
        let mut profile = HeadsetProfile { name, ..Default::default() };
        let level = |name: &str, to: &mut Level| {
            let level = saved.get(name);
            if let Some(value) = level.get("value").number() {
                *to = Level { on: level.get("isEnabled").is_true(), level: value.clamp(0.0, 100.0) as u8 };
            }
        };
        level("micSideTone", &mut profile.sidetone);
        level("bassBoost", &mut profile.sound.bass_boost);
        level("soundNormalization", &mut profile.sound.normalization);
        level("voiceClarity", &mut profile.sound.voice_clarity);
        // Its name changed with a version of Synapse.
        level("ambientNoiseReduction", &mut profile.microphone.noise_reduction);
        level("micAmbientNoiseReduction", &mut profile.microphone.noise_reduction);
        level("micVoiceClarity", &mut profile.microphone.clarity);
        level("micVolumeNormalization", &mut profile.microphone.normalization);
        profile.surround.on = *saved.get("thxSpatialAudio").get("isEnabled") != Json::Bool(false);

        let equalizer = saved.get("audioEqualizer");
        let presets = equalizer.get("presets");
        let (group, usual) = if equalizer.get("selectedMode").text() == Some("esports") {
            ("esports", "csgo")
        } else {
            ("standard", "game")
        };
        let chosen = presets.get("selectedPreset").get(group).text().unwrap_or(usual);
        let bands_of = |group: &str, name: &str| {
            let preset = presets.get(group).list().iter().find(|preset| preset.get("name").text() == Some(name))?;
            gains(preset.get("current"))
        };
        profile.sound.bands = bands_of("standard", "custom").unwrap_or_default();
        if let Some(bands) = bands_of(group, chosen) {
            let is_same =
                |choice: &&SoundEqualizer| Sound { equalizer: **choice, ..Default::default() }.gains() == Some(bands);
            let same = SoundEqualizer::ALL.iter().find(is_same).filter(|_| chosen != "custom");
            // Synapse lets people change its own ones too, and has had other ones before.
            match same {
                Some(same) => profile.sound.equalizer = *same,
                None => (profile.sound.equalizer, profile.sound.bands) = (SoundEqualizer::Custom, bands),
            }
        }

        let voice = saved.get("equalizer");
        let decibels = voice.get("customBands").list().iter().map(|band| band.get("decibel").clone());
        if let Some(bands) = gains(&Json::List(decibels.collect())) {
            profile.microphone.bands = bands;
        }
        profile.microphone.equalizer = match voice.get("mode").text().unwrap_or_default() {
            "micboost" => VoiceEqualizer::Boost,
            "broadcast" => VoiceEqualizer::Broadcast,
            "conference" => VoiceEqualizer::Conference,
            "custom" => VoiceEqualizer::Custom,
            _ => VoiceEqualizer::Flat,
        };
        profile
    });
    Headset { profile, parts: None, profiles }
}

fn gains(list: &Json) -> Option<Bands> {
    let gains: Option<Vec<i8>> = list.list().iter().map(|gain| Some(gain.number()? as i8)).collect();
    gains?.try_into().ok()
}
