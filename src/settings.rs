//! The settings, which the settings window writes and the running program follows.
//!
//! They are in `%APPDATA%\synapse-rs\settings.toml`. While the settings window tries something on the devices, that is
//! in `preview.toml` next to it, and counts for as long as the window holds [`Trial`].

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Threading::{
    CreateMutexW, INFINITE, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows::core::{HSTRING, Owned};

use crate::action::{Action, Click, Switch};
use crate::devices::{self, HeadsetModel, MouseModel};
use crate::macros::Macro;
use crate::{Result, synapse};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Settings {
    /// By the name of the model in [`devices::MICE`].
    pub mice: BTreeMap<String, Mouse>,
    /// By the name of the model in [`devices::HEADSETS`]. Those with [`Parts`] have a name of their own.
    pub headsets: BTreeMap<String, Headset>,
    pub macros: Vec<Macro>,
}

/// A device's settings for one purpose, such as a game.
pub trait Profile: Clone + Default + PartialEq {
    fn name(&mut self) -> &mut String;
    fn is_called(&self, name: &str) -> bool;
    /// The programs with which it counts, whatever profile was chosen.
    fn programs(&self) -> &[String];
    fn programs_mut(&mut self) -> &mut Vec<String>;
}

macro_rules! profile {
    ($name:ident) => {
        impl Profile for $name {
            fn name(&mut self) -> &mut String {
                &mut self.name
            }

            fn is_called(&self, name: &str) -> bool {
                self.name == name
            }

            fn programs(&self) -> &[String] {
                &self.programs
            }

            fn programs_mut(&mut self) -> &mut Vec<String> {
                &mut self.programs
            }
        }
    };
}

/// The number of the profile that counts while this program is in use: its own one, or else the chosen one.
pub fn current<P: Profile>(profiles: &[P], chosen: &str, program: &str) -> usize {
    let is_for = |profile: &P| profile.programs().iter().any(|one| one.eq_ignore_ascii_case(program));
    let own = if program.is_empty() { None } else { profiles.iter().position(is_for) };
    own.or_else(|| profiles.iter().position(|profile| profile.is_called(chosen))).unwrap_or(0)
}

/// The name of the profile to go to from this one, if there is one.
pub fn neighbour<P: Profile>(profiles: &mut [P], chosen: &str, to: &Switch) -> Option<String> {
    let count = profiles.len();
    let now = current(profiles, chosen, "");
    let next = match to {
        _ if count == 0 => return None,
        Switch::Next => (now + 1) % count,
        Switch::Previous => (now + count - 1) % count,
        Switch::To(name) => profiles.iter().position(|profile| profile.is_called(name))?,
    };
    Some(profiles[next].name().clone())
}

/// What the first profile is called.
const FIRST: &str = "Default";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Mouse {
    /// The one that was chosen.
    pub profile: String,
    /// Minutes until the mouse goes to sleep.
    pub sleep_after: u8,
    /// From when on the battery is low, in percent.
    pub low_battery: u8,
    pub lift: Lift,
    pub profiles: Vec<MouseProfile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct MouseProfile {
    pub name: String,
    pub programs: Vec<String>,
    /// How often the mouse says where it is, in times per second.
    pub polling: u16,
    /// The steps of the sensitivity.
    pub dpi: Vec<u16>,
    /// The number of the step to start with, from 1.
    pub stage: u8,
    /// Buttons that do something else than usual.
    pub buttons: BTreeMap<String, Action>,
    /// The same while Hypershift is held.
    pub hypershift: BTreeMap<String, Action>,
}

profile!(MouseProfile);

choices! {
    /// How far the mouse has to be lifted until the pointer stops, and how close it has to come until it goes on.
    Lift {
        /// Nothing is sent to the mouse, so that it stays as it is.
        #[default]
        Unchanged = "As the mouse has it",
        Low = "Low",
        Medium = "Medium",
        High = "High",
        MediumLow = "Stop at medium, go on at low",
        HighLow = "Stop at high, go on at low",
        HighMedium = "Stop at high, go on at medium",
    }
}

impl Lift {
    /// The kind and the number in the message.
    pub fn code(self) -> Option<(u8, u8)> {
        Some(match self {
            Self::Unchanged => return None,
            Self::Low => (1, 0),
            Self::Medium => (1, 1),
            Self::High => (1, 2),
            Self::MediumLow => (2, 0),
            Self::HighLow => (2, 1),
            Self::HighMedium => (2, 2),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Headset {
    pub profile: String,
    /// What it consists of, if it is not one of the models.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Parts>,
    pub profiles: Vec<HeadsetProfile>,
}

/// An output and a microphone of any devices, which are used together.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Parts {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Part>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub microphone: Option<Part>,
}

/// An output or a microphone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Part {
    pub name: String,
    /// What Windows calls it. That changes when it is plugged in somewhere else.
    pub id: String,
    /// The device that it belongs to, such as `USB\VID_06CB&PID_1595&MI_00`. That stays.
    pub device: String,
}

impl Headset {
    /// One that somebody put together. At first it sounds as it did before.
    pub fn of(parts: Parts) -> Self {
        Self { profile: FIRST.into(), parts: Some(parts), profiles: vec![HeadsetProfile::plain()] }
    }

    /// What a new profile is like.
    pub fn usual_profile(&self) -> HeadsetProfile {
        if self.parts.is_some() { HeadsetProfile::plain() } else { HeadsetProfile::default() }
    }
}

impl HeadsetProfile {
    /// Changes nothing.
    fn plain() -> Self {
        let sound = Sound { equalizer: SoundEqualizer::Flat, ..Default::default() };
        Self { surround: Surround { on: false, ..Default::default() }, sound, ..Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct HeadsetProfile {
    pub name: String,
    pub programs: Vec<String>,
    /// How loud your own voice is.
    pub sidetone: Level,
    pub surround: Surround,
    pub sound: Sound,
    pub microphone: Microphone,
}

profile!(HeadsetProfile);

/// THX Spatial Audio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Surround {
    pub on: bool,
    pub mode: String,
    /// Other modes for some programs.
    pub programs: BTreeMap<String, String>,
}

impl Surround {
    pub const USUAL_MODES: &[&str] = &["Game Mode", "Cinema Mode", "Music Mode"];

    /// The mode after this one, for a button that goes through them.
    pub fn next_mode(mode: &str) -> &'static str {
        let index = Self::USUAL_MODES.iter().position(|other| *other == mode);
        Self::USUAL_MODES[index.map_or(0, |index| (index + 1) % Self::USUAL_MODES.len())]
    }

    pub fn mode_for(&self, program: &str) -> &str {
        let own = self.programs.iter().find(|(name, _)| name.eq_ignore_ascii_case(program));
        own.map_or(&self.mode, |(_, mode)| mode)
    }
}

/// Something that can be switched on, and how strong it is, from 0 to 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Level {
    pub on: bool,
    pub level: u8,
}

/// How loud each of ten ranges of tones is, in dB.
pub type Bands = [i8; 10];

/// The middle of these ranges, in Hz.
pub const FREQUENCIES: [u16; 10] = [31, 63, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/// The highest and, with a minus, the lowest value of a range.
pub const HIGHEST_GAIN: i8 = 12;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Sound {
    pub equalizer: SoundEqualizer,
    /// For [`SoundEqualizer::Custom`].
    pub bands: Bands,
    pub bass_boost: Level,
    /// Makes quiet things louder and loud ones quieter.
    pub normalization: Level,
    pub voice_clarity: Level,
}

choices! {
    SoundEqualizer {
        #[default]
        Game = "Game",
        Movie = "Movie",
        Music = "Music",
        ApexLegends = "Apex Legends",
        CallOfDuty = "Call of Duty",
        CounterStrike = "Counter-Strike",
        Fortnite = "Fortnite",
        Valorant = "Valorant",
        Flat = "Flat",
        /// Each of THX's modes comes with one.
        Mode = "From the surround mode",
        Custom = "Custom",
    }
}

impl Sound {
    /// Whether it leaves everything as it is.
    pub fn is_plain(&self) -> bool {
        let levels = [self.bass_boost, self.normalization, self.voice_clarity];
        self.gains().unwrap_or_default() == [0; 10] && !levels.iter().any(|level| level.on)
    }

    /// What the equalizer is to be set to, unless that is up to the mode.
    pub fn gains(&self) -> Option<Bands> {
        Some(match self.equalizer {
            SoundEqualizer::Game => [-3, -3, -4, 0, 5, 5, 4, 1, 0, -1],
            SoundEqualizer::Movie => [4, 4, 3, 0, -3, -1, 3, 5, 2, 1],
            SoundEqualizer::Music => [2, 2, 1, 1, 2, 3, 3, 3, 1, 0],
            SoundEqualizer::ApexLegends => [-1, 0, 0, 0, -1, 0, 2, 3, 2, 3],
            SoundEqualizer::CallOfDuty => [-2, 0, 3, 3, 3, 3, 0, 0, 0, 0],
            SoundEqualizer::CounterStrike => [-5, -4, 3, 5, 3, -2, 1, 5, 4, -4],
            SoundEqualizer::Fortnite => [-4, 5, 5, -4, -5, 4, 5, 3, -4, 4],
            SoundEqualizer::Valorant => [0, 0, 0, 0, 0, 1, 4, 4, 4, -3],
            SoundEqualizer::Flat => [0; 10],
            SoundEqualizer::Mode => return None,
            SoundEqualizer::Custom => self.bands,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Microphone {
    pub equalizer: VoiceEqualizer,
    /// For [`VoiceEqualizer::Custom`].
    pub bands: Bands,
    /// Whether the microphone is silent while nothing is louder than this many dB.
    pub gate: bool,
    pub gate_below: i8,
    pub noise_reduction: Level,
    pub clarity: Level,
    pub normalization: Level,
}

choices! {
    VoiceEqualizer {
        #[default]
        Flat = "Flat",
        Boost = "Mic boost",
        Broadcast = "Broadcast",
        Conference = "Conference",
        Custom = "Custom",
    }
}

impl Microphone {
    /// Whether it leaves everything as it is.
    pub fn is_plain(&self) -> bool {
        let levels = [self.noise_reduction, self.clarity, self.normalization];
        self.gains() == [0; 10] && !self.gate && !levels.iter().any(|level| level.on)
    }

    pub fn gains(&self) -> Bands {
        match self.equalizer {
            VoiceEqualizer::Flat => [0; 10],
            VoiceEqualizer::Boost => [0, 2, 3, 4, 5, 5, 5, 4, 3, 1],
            VoiceEqualizer::Broadcast => [4, 4, 4, 3, -2, -7, -4, -2, -3, -5],
            VoiceEqualizer::Conference => [-8, -7, -5, -3, -1, 1, 3, 2, 1, 0],
            VoiceEqualizer::Custom => self.bands,
        }
    }
}

impl Default for Mouse {
    fn default() -> Self {
        let lift = Lift::default();
        Self { profile: FIRST.into(), sleep_after: 5, low_battery: 5, lift, profiles: vec![MouseProfile::default()] }
    }
}

impl Default for MouseProfile {
    fn default() -> Self {
        Self {
            name: FIRST.into(),
            programs: Vec::new(),
            polling: 1000,
            dpi: vec![800, 1800, 3600, 7200, 16000],
            stage: 2,
            buttons: BTreeMap::new(),
            hypershift: BTreeMap::new(),
        }
    }
}

impl Default for Headset {
    fn default() -> Self {
        Self { profile: FIRST.into(), parts: None, profiles: vec![HeadsetProfile::default()] }
    }
}

impl Default for HeadsetProfile {
    fn default() -> Self {
        Self {
            name: FIRST.into(),
            programs: Vec::new(),
            sidetone: Level { on: false, level: 50 },
            surround: Surround::default(),
            sound: Sound::default(),
            microphone: Microphone::default(),
        }
    }
}

impl Default for Surround {
    fn default() -> Self {
        Self { on: true, mode: Self::USUAL_MODES[0].into(), programs: BTreeMap::new() }
    }
}

impl Default for Level {
    fn default() -> Self {
        Self { on: false, level: 55 }
    }
}

impl Default for Microphone {
    fn default() -> Self {
        Self {
            equalizer: VoiceEqualizer::default(),
            bands: [0; 10],
            gate: false,
            gate_below: -45,
            noise_reduction: Level::default(),
            clarity: Level::default(),
            normalization: Level::default(),
        }
    }
}

impl MouseProfile {
    /// What a button does. Without Hypershift nothing else would end the second layer, so that button is the same in
    /// both.
    pub fn action(&self, model: &MouseModel, button: &devices::Button, hypershift: bool) -> Action {
        let own = |layer: &BTreeMap<String, Action>| layer.get(button.id).cloned();
        let normal = own(&self.buttons).unwrap_or_else(|| button.usual());
        // Without a left click, nobody could click on anything to change that.
        if !hypershift && button.id == model.buttons[0].id && !self.has_left_click(model) {
            return Action::Click(Click::Left);
        }
        if !hypershift || normal == Action::Hypershift {
            return normal;
        }
        own(&self.hypershift).unwrap_or_else(|| button.usual())
    }

    /// Whether some button is a left click.
    pub fn has_left_click(&self, model: &MouseModel) -> bool {
        let is_left = |button: &devices::Button| {
            let action = self.buttons.get(button.id).cloned().unwrap_or_else(|| button.usual());
            action == Action::Click(Click::Left)
        };
        model.buttons.iter().any(is_left)
    }
}

impl Settings {
    /// The settings of a mouse, or the usual ones.
    pub fn mouse(&self, model: &MouseModel) -> Mouse {
        self.mice.get(model.id).cloned().unwrap_or_default()
    }

    pub fn headset(&self, model: &HeadsetModel) -> Headset {
        self.headsets.get(model.id).cloned().unwrap_or_default()
    }

    /// Whether there is something for the device with this id.
    pub fn has(&self, id: &str) -> bool {
        self.mice.contains_key(id) || self.headsets.contains_key(id)
    }

    /// What there is before anything was saved: what Synapse knows, or else its usual settings.
    pub fn first() -> Self {
        let mut settings = synapse::settings().unwrap_or_default();
        settings.fit();
        settings
    }

    /// Brings all numbers into the range that the devices can take.
    fn fit(&mut self) {
        for (id, mouse) in &mut self.mice {
            mouse.sleep_after = mouse.sleep_after.clamp(1, 15);
            mouse.low_battery = mouse.low_battery.min(50);
            if mouse.profiles.is_empty() {
                mouse.profiles.push(MouseProfile::default());
            }
            let Some(model) = devices::MICE.iter().find(|model| model.id == id) else { continue };
            for profile in &mut mouse.profiles {
                profile.fit(model);
            }
        }
        for headset in self.headsets.values_mut() {
            if headset.profiles.is_empty() {
                headset.profiles.push(headset.usual_profile());
            }
            for profile in &mut headset.profiles {
                let (sound, microphone) = (&mut profile.sound, &mut profile.microphone);
                let levels = [&mut profile.sidetone, &mut sound.bass_boost, &mut sound.normalization];
                let more = [&mut sound.voice_clarity, &mut microphone.noise_reduction, &mut microphone.clarity];
                for level in levels.into_iter().chain(more).chain([&mut microphone.normalization]) {
                    level.level = level.level.min(100);
                }
                for gain in sound.bands.iter_mut().chain(&mut microphone.bands) {
                    *gain = (*gain).clamp(-HIGHEST_GAIN, HIGHEST_GAIN);
                }
                microphone.gate_below = microphone.gate_below.clamp(-80, 0);
            }
        }
    }

    /// Finds names that mean nothing, which would otherwise be ignored without a word.
    fn check(&self) -> Result<()> {
        for (id, mouse) in &self.mice {
            let Some(model) = devices::MICE.iter().find(|model| model.id == id) else { continue };
            for profile in &mouse.profiles {
                if let Some(id) =
                    profile.buttons.keys().chain(profile.hypershift.keys()).find(|id| model.button(id).is_none())
                {
                    return Err(format!("the {} has no button \"{id}\"", model.name));
                }
            }
        }
        let is_known = |id: &String| devices::HEADSETS.iter().any(|model| model.id == id);
        match self.headsets.iter().find(|(id, headset)| headset.parts.is_some() && is_known(id)) {
            Some((id, _)) => Err(format!("\"{id}\" is a headset that needs no parts")),
            None => Ok(()),
        }
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        // Some Windows editors start a file with a byte-order mark.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut settings: Self = toml::from_str(text).map_err(|error| {
            let before = text.bytes().take(error.span().map_or(0, |span| span.start));
            format!("line {}: {}", before.filter(|byte| *byte == b'\n').count() + 1, error.message())
        })?;
        settings.check()?;
        settings.fit();
        Ok(settings)
    }

    pub fn to_toml(&self) -> String {
        let settings = toml::to_string(self).expect("all settings can be written as TOML");
        format!(
            "# The settings of synapse-rs, written by its settings window. The devices follow this file.\n{settings}"
        )
    }

    /// Reads a file. There need not be one.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text).map(Some).map_err(|problem| format!("{}, {problem}", name(path))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("Could not read {}: {error}", name(path))),
        }
    }

    /// Writes a file, by way of a temporary one, so that nobody ever reads half of it.
    pub fn save(&self, path: &Path) -> Result<()> {
        let write = || {
            path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
            let new = path.with_extension("new");
            std::fs::write(&new, self.to_toml())?;
            std::fs::rename(new, path)
        };
        write().map_err(|error| format!("Could not write {}: {error}", name(path)))
    }

    /// Changes a file, for the icon next to the clock and the buttons that switch something.
    pub fn change(path: &Path, change: impl FnOnce(&mut Self)) -> Result<()> {
        let mut settings = Self::load(path)?.unwrap_or_else(Self::first);
        change(&mut settings);
        settings.save(path)
    }
}

impl MouseProfile {
    pub fn fit(&mut self, model: &MouseModel) {
        self.dpi.truncate(model.stages);
        if self.dpi.is_empty() {
            self.dpi.push(800);
        }
        for dpi in &mut self.dpi {
            *dpi = model.fit_dpi(*dpi);
        }
        self.stage = self.stage.clamp(1, self.dpi.len() as u8);
        let near = |polling: &&u16| polling.abs_diff(self.polling);
        self.polling = model.polling.iter().min_by_key(near).copied().unwrap_or(1000);
    }
}

impl MouseModel {
    /// The closest sensitivity that the mouse can have.
    pub fn fit_dpi(&self, dpi: u16) -> u16 {
        let dpi = dpi.clamp(self.lowest_dpi, self.highest_dpi);
        (dpi + self.dpi_step / 2) / self.dpi_step * self.dpi_step
    }
}

/// The name of a file, for messages.
fn name(path: &Path) -> std::path::Display<'_> {
    path.file_name().map_or(path, Path::new).display()
}

/// `%APPDATA%\synapse-rs\settings.toml`.
pub fn default_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("synapse-rs").join("settings.toml"))
}

/// The file with the settings that are being tried.
fn preview_path(settings: &Path) -> PathBuf {
    settings.with_file_name("preview.toml")
}

/// The settings that count at the moment, as the running program follows them.
pub struct Source {
    saved: Watch,
    preview: Watch,
    trying: bool,
    /// Tells when a file in the folder changes.
    folder: Option<Changes>,
}

impl Source {
    pub fn new(path: PathBuf) -> Self {
        let folder = path.parent().and_then(|folder| {
            // Windows can only watch a folder that is there.
            std::fs::create_dir_all(folder).ok()?;
            Changes::of(folder)
        });
        Self { preview: Watch::new(preview_path(&path)), saved: Watch::new(path), trying: false, folder }
    }

    /// The settings, if they changed since the last call. The first call always has them. A problem comes back with
    /// every call until it is solved.
    pub fn changed(&mut self) -> Option<Result<Settings>> {
        // A preview without a trial is left over from a window that crashed.
        let trying = self.preview.path.exists() && Trial::is_on(&self.preview.path);
        let switched = trying != self.trying;
        self.trying = trying;
        let file = if trying { &mut self.preview } else { &mut self.saved };
        if !(file.changed() || switched) {
            return None;
        }
        let settings = Settings::load(&file.path);
        match settings {
            // The trial ended this very moment.
            Ok(None) if trying => return None,
            // Another program may have the file open for a moment.
            Err(_) => file.seen = None,
            _ => {}
        }
        Some(settings.map(|settings| settings.unwrap_or_else(Settings::first)))
    }

    /// Whether the last settings are only being tried.
    pub fn is_trying(&self) -> bool {
        self.trying
    }

    /// Waits until there may be something new, without using the processor in the meantime.
    pub fn wait(&self) {
        let often = Duration::from_millis(250);
        match &self.folder {
            // Nothing tells when a window crashes during a trial, and after a problem it is worth another look soon.
            Some(folder) if self.trying || self.saved.seen.is_none() => folder.wait(often.as_millis() as u32),
            Some(folder) => folder.wait(INFINITE),
            None => std::thread::sleep(often),
        }
    }
}

/// A file, watched by its time of change and size.
pub struct Watch {
    path: PathBuf,
    seen: Option<Option<(SystemTime, u64)>>,
}

impl Watch {
    pub fn new(path: PathBuf) -> Self {
        Self { path, seen: None }
    }

    /// Whether the file changed, appeared or disappeared since the last call, or this is the first.
    pub fn changed(&mut self) -> bool {
        let stamp = std::fs::metadata(&self.path).ok().and_then(|file| Some((file.modified().ok()?, file.len())));
        self.seen.replace(stamp) != Some(stamp)
    }
}

/// What Windows tells about the files in a folder.
struct Changes(HANDLE);

// The handle can be used from every thread.
unsafe impl Send for Changes {}

impl Changes {
    fn of(folder: &Path) -> Option<Self> {
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        unsafe { FindFirstChangeNotificationW(&HSTRING::from(folder), false, what) }.ok().map(Self)
    }

    /// Waits for a change since the last call, but no longer than so many milliseconds.
    fn wait(&self, patience: u32) {
        unsafe {
            if WaitForSingleObject(self.0, patience) == WAIT_OBJECT_0 {
                _ = FindNextChangeNotification(self.0);
            }
        }
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        _ = unsafe { FindCloseChangeNotification(self.0) };
    }
}

/// Settings that are tried on the devices without being saved. It ends when this is dropped, or when the program that
/// has it ends in whatever way.
pub struct Trial {
    path: PathBuf,
    _lock: Owned<HANDLE>,
}

/// The name of a mutex that exists during a trial with this file.
fn lock_name(preview: &Path) -> HSTRING {
    let path = std::path::absolute(preview).unwrap_or_else(|_| preview.to_owned());
    // A name can be neither as long as a path nor have its backslashes.
    let mut hasher = DefaultHasher::new();
    path.to_string_lossy().to_lowercase().hash(&mut hasher);
    HSTRING::from(format!(r"Local\synapse-rs trial {:x}", hasher.finish()))
}

impl Trial {
    pub fn start(settings: &Settings, path: &Path) -> Result<Self> {
        // The file comes last, because the running program looks when it appears.
        let path = preview_path(path);
        let lock = unsafe { CreateMutexW(None, false, &lock_name(&path)) };
        let lock = lock.map_err(|error| format!("Could not try this on the devices: {error}"))?;
        let trial = Self { path, _lock: unsafe { Owned::new(lock) } };
        trial.change(settings)?;
        Ok(trial)
    }

    pub fn change(&self, settings: &Settings) -> Result<()> {
        settings.save(&self.path)
    }

    fn is_on(preview: &Path) -> bool {
        let lock = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &lock_name(preview)) };
        lock.is_ok_and(|lock| {
            drop(unsafe { Owned::new(lock) });
            true
        })
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        _ = std::fs::remove_file(&self.path);
    }
}
