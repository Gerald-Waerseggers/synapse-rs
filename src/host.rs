//! Does on the PC what a mouse cannot do by itself: macros, opening things, typing, other profiles, and the microphone.
//!
//! Such a button sends the number of a media key that does not exist. Windows and other programs do nothing with it,
//! and this program listens for it. It also hears when the button is let go.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use crate::action::{Action, Click, Play, Shortcut, Sound, Switch};
use crate::audio::{self, Volume};
use crate::combo;
use crate::crew::Event;
use crate::devices::{HEADSETS, MouseModel};
use crate::input;
use crate::keys::{Key, Keys};
use crate::log;
use crate::macros::{Computer, Playing, parts};
use crate::mouse::button_of;
use crate::settings::{Headset, HeadsetProfile, Settings, Surround, current, neighbour};

/// The first number of those that no media key has. USB leaves 110 to 14F free.
const FIRST: u16 = 0x110;
/// Those of the second layer come after as many.
const LAYER: u16 = 0x20;
/// What the wheel sends while it changes the sensitivity. No mouse has as many buttons.
pub const TURN_UP: u16 = FIRST + 0x1e;
pub const TURN_DOWN: u16 = FIRST + 0x1f;

/// The number that a button sends when the PC has to do something.
pub fn code(button: usize, hypershift: bool) -> u16 {
    FIRST + if hypershift { LAYER } else { 0 } + button as u16
}

pub enum Note {
    Common(Event),
    /// All buttons of a mouse that are held now and have such a number.
    Buttons {
        mouse: &'static MouseModel,
        pressed: Vec<u16>,
    },
    /// Somebody changed a step of the sensitivity with the wheel.
    Sensitivity {
        mouse: &'static MouseModel,
        stage: u8,
        dpi: u16,
    },
}

impl From<Event> for Note {
    fn from(event: Event) -> Self {
        Self::Common(event)
    }
}

/// A button, by the model of its mouse and its number.
type Place = (&'static str, u16);

pub struct Host {
    notes: Receiver<Note>,
    settings: Arc<Settings>,
    /// The file to change when somebody goes to another profile.
    file: Option<PathBuf>,
    program: String,
    pressed: HashMap<&'static str, Vec<u16>>,
    playing: HashMap<Place, Playing>,
    /// Which part of a macro comes next.
    sequences: HashMap<Place, usize>,
    /// Until when the list of open windows stays, for which Alt is held.
    list_until: Option<Instant>,
}

/// How long the list of open windows stays after the last press.
const LIST: Duration = Duration::from_millis(700);
/// How much louder or quieter the microphone gets each time.
const VOLUME_STEP: f32 = 0.05;

impl Host {
    pub fn new(notes: Receiver<Note>, settings: Arc<Settings>, file: Option<PathBuf>) -> Self {
        Self {
            notes,
            settings,
            file,
            program: String::new(),
            pressed: HashMap::new(),
            playing: HashMap::new(),
            sequences: HashMap::new(),
            list_until: None,
        }
    }

    pub fn run(mut self) {
        loop {
            let note = match self.list_until {
                Some(until) => match self.notes.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Err(RecvTimeoutError::Timeout) => {
                        self.close_list();
                        continue;
                    }
                    note => note.map_err(|_| ()),
                },
                None => self.notes.recv().map_err(|_| ()),
            };
            match note {
                Ok(Note::Buttons { mouse, pressed }) => self.compare(mouse, pressed),
                Ok(Note::Sensitivity { mouse, stage, dpi }) => self.keep_sensitivity(mouse, stage, dpi),
                Ok(Note::Common(Event::Settings { settings, .. })) => self.settings = settings,
                Ok(Note::Common(Event::Program(program))) => self.program = program,
                Ok(Note::Common(Event::Sleep(_))) => self.stop_all(),
                Ok(Note::Common(Event::Devices | Event::Wake)) => {}
                Ok(Note::Common(Event::Stop(_))) | Err(()) => return self.stop_all(),
            }
        }
    }

    /// Finds out what was pressed and what was let go.
    fn compare(&mut self, mouse: &'static MouseModel, pressed: Vec<u16>) {
        let before = self.pressed.insert(mouse.id, pressed.clone()).unwrap_or_default();
        for code in before.iter().filter(|code| !pressed.contains(code)) {
            self.release((mouse.id, *code));
        }
        for code in pressed.iter().filter(|code| !before.contains(code)) {
            if let Some(action) = self.action(mouse, *code) {
                self.press((mouse.id, *code), action);
            }
        }
    }

    fn action(&self, model: &'static MouseModel, code: u16) -> Option<Action> {
        let (button, hypershift) = button_of(model, code)?;
        let mouse = self.settings.mice.get(model.id)?;
        let profile = mouse.profiles.get(current(&mouse.profiles, &mouse.profile, &self.program))?;
        Some(profile.action(model, button, hypershift))
    }

    fn press(&mut self, place: Place, action: Action) {
        self.playing.retain(|_, playing| !playing.is_over());
        match action {
            Action::Macro { name, play } => self.play(place, &name, play),
            Action::Windows(Shortcut::NextApp) => self.walk_list(Keys { modifiers: 0, key: Some(Key::TAB) }),
            Action::Windows(Shortcut::PreviousApp) => self.walk_list(Keys { modifiers: 2, key: Some(Key::TAB) }),
            Action::Windows(Shortcut::LargerPage) => zoom(Click::ScrollUp),
            Action::Windows(Shortcut::SmallerPage) => zoom(Click::ScrollDown),
            Action::Open { file, arguments } => open(&file, &arguments),
            Action::Text(text) => input::text(&text),
            Action::Profile(to) => self.go_to_profile(place.0, &to),
            Action::Sound(sound) => self.sound(sound),
            // The mouse does the others, or the part of this program that looks after it.
            _ => {}
        }
    }

    fn release(&mut self, place: Place) {
        let play = self.playing.get(&place).map(|playing| playing.play);
        if play == Some(Play::WhileHeld)
            && let Some(playing) = self.playing.remove(&place)
        {
            playing.stop();
        }
    }

    fn play(&mut self, place: Place, name: &str, play: Play) {
        if let Some(playing) = self.playing.remove(&place) {
            if play == Play::Toggle {
                return playing.stop();
            }
            // It goes on to its end first.
            self.playing.insert(place, playing);
            return;
        }
        let Some(found) = self.settings.macros.iter().find(|one| one.name == name) else {
            return log(&format!("There is no macro \"{name}\""));
        };
        let steps = if play == Play::Sequence {
            let parts = parts(&found.steps);
            if parts.is_empty() {
                return;
            }
            let next = self.sequences.entry(place).or_default();
            let part = parts[*next % parts.len()].clone();
            *next = (*next + 1) % parts.len();
            part
        } else {
            found.steps.clone()
        };
        self.playing.insert(place, Playing::start(steps, play, Computer));
    }

    /// Goes one further in the list of open windows, which stays for a moment.
    fn walk_list(&mut self, keys: Keys) {
        if self.list_until.is_none() {
            input::key(Key::ALT, true);
        }
        input::tap(keys);
        self.list_until = Some(Instant::now() + LIST);
    }

    fn close_list(&mut self) {
        if self.list_until.take().is_some() {
            input::key(Key::ALT, false);
        }
    }

    /// Lets go of everything, before nobody listens any more.
    fn stop_all(&mut self) {
        self.close_list();
        for (_, playing) in self.playing.drain() {
            playing.stop();
        }
    }

    /// Everybody follows the file, so it is enough to change that.
    fn change(&self, change: impl FnOnce(&mut Settings)) {
        if let Some(Err(problem)) = self.file.as_deref().map(|file| Settings::change(file, change)) {
            log(&problem);
        }
    }

    fn go_to_profile(&self, mouse: &str, to: &Switch) {
        self.change(|settings| {
            if let Some(mouse) = settings.mice.get_mut(mouse)
                && let Some(name) = neighbour(&mut mouse.profiles, &mouse.profile, to)
            {
                mouse.profile = name;
            }
        });
    }

    fn keep_sensitivity(&self, model: &MouseModel, stage: u8, dpi: u16) {
        self.change(|settings| {
            let Some(mouse) = settings.mice.get_mut(model.id) else { return };
            let index = current(&mouse.profiles, &mouse.profile, &self.program);
            let Some(profile) = mouse.profiles.get_mut(index) else { return };
            if let Some(step) = profile.dpi.get_mut(usize::from(stage) - 1) {
                (*step, profile.stage) = (dpi, stage);
            }
        });
    }

    fn sound(&self, sound: Sound) {
        let microphone = |change: &dyn Fn(&Volume) -> windows::core::Result<()>| {
            if let Err(error) = Volume::of_usual_microphone().and_then(|volume| change(&volume)) {
                log(&format!("Could not change the microphone: {}", error.message()));
            }
        };
        match sound {
            Sound::MuteAll => {
                let both = || {
                    let (output, microphone) = (Volume::of_usual_output()?, Volume::of_usual_microphone()?);
                    // Afterwards both are the same, also when only one of them was silent before.
                    let on = !(output.is_muted()? && microphone.is_muted()?);
                    output.mute(on)?;
                    microphone.mute(on)
                };
                if let Err(error) = both() {
                    log(&format!("Could not mute everything: {}", error.message()));
                }
            }
            Sound::MuteMicrophone => microphone(&|volume| volume.mute(!volume.is_muted()?)),
            Sound::MicrophoneUp => microphone(&|volume| volume.set_level(volume.level()? + VOLUME_STEP)),
            Sound::MicrophoneDown => microphone(&|volume| volume.set_level(volume.level()? - VOLUME_STEP)),
            Sound::Surround | Sound::NextMode | Sound::Sidetone => self.change(|settings| {
                let found = audio::others();
                let is_there = |id: &str, headset: &Headset| match &headset.parts {
                    Some(parts) => !combo::endpoints(parts, &found).is_empty(),
                    None => HEADSETS.iter().any(|model| model.id == id && model.is_connected()),
                };
                let headsets = settings.headsets.iter_mut().filter(|(id, headset)| is_there(id, headset));
                let mut profiles: Vec<&mut HeadsetProfile> = headsets
                    .filter_map(|(_, headset)| {
                        let index = current(&headset.profiles, &headset.profile, &self.program);
                        headset.profiles.get_mut(index)
                    })
                    .collect();
                // Afterwards all are the same, also when only some of them were on before.
                let is_on = |profile: &HeadsetProfile| match sound {
                    Sound::Surround => profile.surround.on,
                    _ => profile.sidetone.on,
                };
                let on = !profiles.iter().all(|profile| is_on(profile));
                for profile in &mut profiles {
                    match sound {
                        Sound::Surround => profile.surround.on = on,
                        Sound::Sidetone => profile.sidetone.on = on,
                        _ => profile.surround.mode = Surround::next_mode(&profile.surround.mode).into(),
                    }
                }
            }),
        }
    }
}

/// Makes what is in the window larger or smaller, for which programs want Ctrl and the wheel.
fn zoom(turn: Click) {
    input::key(Key::CTRL, true);
    input::click(turn, true);
    // Some look for the key only when they get to the wheel.
    thread::sleep(Duration::from_millis(10));
    input::key(Key::CTRL, false);
}

/// Opens a program, a file, a folder or a website, as if somebody had double-clicked it.
fn open(file: &str, arguments: &str) {
    let [file, arguments] = [file, arguments].map(|text| HSTRING::from(with_variables(text)));
    let arguments = if arguments.is_empty() { PCWSTR::null() } else { PCWSTR(arguments.as_ptr()) };
    let result = unsafe { ShellExecuteW(None, w!("open"), &file, arguments, None, SW_SHOWNORMAL) };
    // Everything up to 32 is an error.
    if result.0 as usize <= 32 {
        log(&format!("Could not open {file}"));
    }
}

/// Puts in what names such as `%USERPROFILE%` stand for.
fn with_variables(text: &str) -> String {
    let mut whole = [0; 1024];
    let length = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(text), Some(&mut whole)) } as usize;
    // With the zero at its end. One that is too long stays as it is.
    match whole.get(..length) {
        Some([whole @ .., _]) => String::from_utf16_lossy(whole),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::MICE;

    #[test]
    fn each_button_has_its_own_number() {
        let model = &MICE[0];
        let mut codes = Vec::new();
        for hypershift in [false, true] {
            for (index, button) in model.buttons.iter().enumerate() {
                let code = code(index, hypershift);
                let (found, layer) = button_of(model, code).unwrap();
                assert_eq!((found.id, layer), (button.id, hypershift));
                assert!((0x110..=0x14f).contains(&code) && !codes.contains(&code));
                codes.push(code);
            }
        }
        // The volume is not one of them.
        assert!(button_of(model, 0xe9).is_none());
        assert!(button_of(model, 0x118).is_none());
        assert!(button_of(model, TURN_UP).is_none() && button_of(model, TURN_DOWN).is_none());
    }

    #[test]
    fn names_in_percent_signs_are_replaced() {
        let windows = std::env::var("SystemRoot").unwrap();
        assert_eq!(with_variables("%SystemRoot%"), windows);
        assert_eq!(with_variables(r"%SystemRoot%\notepad.exe"), format!(r"{windows}\notepad.exe"));
        assert_eq!(with_variables(r"a%SystemRoot%b%SystemRoot%c"), format!("a{windows}b{windows}c"));
        assert_eq!(with_variables("100%"), "100%");
        assert_eq!(with_variables("%no such name%"), "%no such name%");
        assert_eq!(with_variables("https://example.com/a%20b%20c"), "https://example.com/a%20b%20c");
        assert_eq!(with_variables("notepad"), "notepad");
    }
}
