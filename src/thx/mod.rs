//! THX Spatial Audio, which makes the headphones sound like speakers around you, and also has the equalizer.
//!
//! It is a part of the headset's driver: a service that has the settings, and effects that Windows applies to the
//! sound. The service takes most orders as messages (see [`message`] and [`socket`]), and the rest by way of COM (see
//! [`service`]). `docs/SYNAPSE.md` has the details.

use std::collections::BTreeMap;
use std::path::Path;

use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{HSTRING, w};

use crate::Result;
use crate::audio::Endpoint;
use crate::json::Json;
use crate::settings::{Bands, HeadsetProfile, Level, Microphone};
use message::{Message, Value};
use socket::Socket;

pub mod message;
pub mod service;
pub mod socket;

/// What the headphones should sound like.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub surround: bool,
    /// The name of one of the [`modes`].
    pub mode: String,
    /// Nothing leaves it to the mode.
    pub gains: Option<Bands>,
    pub bass_boost: Level,
    pub normalization: Level,
    pub voice_clarity: Level,
}

impl Sound {
    pub fn of(profile: &HeadsetProfile, program: &str) -> Self {
        let sound = &profile.sound;
        Self {
            surround: profile.surround.on,
            mode: profile.surround.mode_for(program).to_owned(),
            gains: sound.gains(),
            bass_boost: sound.bass_boost,
            normalization: sound.normalization,
            voice_clarity: sound.voice_clarity,
        }
    }
}

// The fields of the messages.
const SEQUENCE: u32 = 1;
mod state {
    pub const SURROUND: u32 = 2;
    pub const HARDWARE: u32 = 3;
    pub const OUTPUT: u32 = 4;
    pub const MODE: u32 = 5;
    pub const GAINS: u32 = 6;
    pub const NORMALIZATION: u32 = 9;
    pub const NORMALIZATION_LEVEL: u32 = 10;
    pub const BASS_BOOST_LEVEL: u32 = 13;
    pub const VOICE_CLARITY_LEVEL: u32 = 14;
    pub const BASS_BOOST: u32 = 17;
    pub const VOICE_CLARITY: u32 = 18;
}

/// What the service says when somebody else changed something in the meantime.
const OUTDATED: u64 = 0x8000_000c;
/// How often to try again then.
const TRIES: usize = 3;

/// A conversation with the service.
pub struct Client {
    socket: Socket,
    address: String,
    /// What this program calls itself. The service remembers for whom it is.
    name: String,
    /// What the service has now.
    state: Message,
}

impl Client {
    pub fn connect(address: &str) -> Result<Self> {
        let name = format!("synapse-rs-{}", std::process::id());
        let socket = Socket::connect(address)?;
        let mut client = Self { socket, address: address.into(), name, state: Message::default() };
        client.register()?;
        Ok(client)
    }

    /// Says for which user this is, and learns what is set now.
    fn register(&mut self) -> Result<()> {
        let answer = self.ask("Register", &Message::default().with(1, std::process::id()))?;
        match answer.message(3) {
            Some(state) => self.state = state,
            None => return Err(problem(&answer)),
        }
        Ok(())
    }

    fn ask(&mut self, kind: &str, message: &Message) -> Result<Message> {
        // The message is in an envelope that says what it is.
        let kind = format!("type.googleapis.com/thx.sa.{kind}");
        let envelope = Message::default().with(1, kind.as_str()).with(2, message);
        let whole = Message::default().with(1, &envelope).with(2, self.name.as_str());
        // The service never answers when one of these three is missing.
        let answer = self.socket.ask(&[
            format!("x-address:{}", self.address).into_bytes(),
            format!("x-originator:{}", self.name).into_bytes(),
            [b"x-payload:".as_slice(), &whole.write()].concat(),
        ])?;
        for part in &answer {
            if let Some(problem) = part.strip_prefix(b"x-Exception:") {
                return Err(format!("THX: {}", String::from_utf8_lossy(problem).trim()));
            }
            let Some(content) = part.strip_prefix(b"x-payload:") else { continue };
            // It comes in the same envelope.
            let inner = Message::read(content).and_then(|whole| whole.message(1)?.message(2));
            return inner.ok_or_else(|| "The THX service sent something unreadable".into());
        }
        Err("The THX service sent an empty answer".into())
    }

    /// Asks for a change, which has the number after that of the last one.
    fn change(&mut self, kind: &str, message: impl Fn(&Message) -> Message) -> Result<()> {
        for _ in 0..TRIES {
            let next = self.state.number(SEQUENCE) as u32 + 1;
            let answer = self.ask(kind, &message(&self.state).with(SEQUENCE, next))?;
            match answer.number(1) {
                0 => {
                    if let Some(state) = answer.message(3) {
                        self.state = state;
                    }
                    return Ok(());
                }
                OUTDATED => self.register()?,
                _ => return Err(problem(&answer)),
            }
        }
        Err("THX: something else keeps changing the sound".into())
    }

    /// Whether this is about the headset with these settings. The service looks after one device at a time.
    fn is_for(&self, settings: &str) -> bool {
        let hardware = self.state.text(state::HARDWARE).to_lowercase();
        !hardware.is_empty() && settings.to_lowercase().contains(&hardware)
    }

    /// Sets the sound. `usual` is the equalizer that comes with the mode.
    pub fn apply(&mut self, sound: &Sound, usual: Option<&[f64]>) -> Result<()> {
        let is_other = self.state.text(state::MODE) != sound.mode || !self.state.is_on(state::SURROUND);
        // Without surround all modes sound the same, and the service does not have all of them.
        if sound.surround && is_other {
            self.change("SetPreset", |now| {
                let key = Message::default()
                    .with(1, sound.mode.as_str())
                    .with(3, true)
                    .with(4, now.text(state::OUTPUT).as_str())
                    .with(5, now.text(state::HARDWARE).as_str());
                Message::default().with(3, &key)
            })?;
        }
        let gains = sound.gains.map(|gains| curve(&gains)).or_else(|| usual.map(<[f64]>::to_vec));
        if with(&self.state, sound, gains.as_deref()) != self.state {
            self.change("State", |now| with(now, sound, gains.as_deref()))?;
        }
        Ok(())
    }
}

/// The same state, but with this sound and these gains.
fn with(state: &Message, sound: &Sound, gains: Option<&[f64]>) -> Message {
    let mut state = state.clone();
    // What is already there stays as it is, so that it is easy to see whether something changes.
    let switch = |state: &mut Message, field, is_on: bool| {
        if state.is_on(field) != is_on {
            state.set(field, is_on);
        }
    };
    switch(&mut state, state::SURROUND, sound.surround);
    let levels = [
        (state::NORMALIZATION, state::NORMALIZATION_LEVEL, sound.normalization),
        (state::BASS_BOOST, state::BASS_BOOST_LEVEL, sound.bass_boost),
        (state::VOICE_CLARITY, state::VOICE_CLARITY_LEVEL, sound.voice_clarity),
    ];
    for (field, level_field, level) in levels {
        switch(&mut state, field, level.on);
        if state.double(level_field) != f64::from(level.level) {
            state.set(level_field, f64::from(level.level));
        }
    }
    if let Some(gains) = gains
        && state.doubles(state::GAINS) != gains
    {
        state.set(state::GAINS, Value::from(gains));
    }
    state
}

/// The service has 31 ranges of tones where people have 10. Synapse gives three to each, after a first one with 0.
fn curve(gains: &Bands) -> Vec<f64> {
    let each = gains.iter().flat_map(|gain| [f64::from(*gain); 3]);
    std::iter::once(0.0).chain(each).collect()
}

fn problem(answer: &Message) -> String {
    let text = answer.text(2);
    let text = text.trim();
    if text.is_empty() { format!("THX refused this ({:08X})", answer.number(1)) } else { format!("THX: {text}") }
}

/// Sets what is played, for one of the headset's outputs.
pub fn apply(output: &Endpoint, sound: &Sound) -> Result<()> {
    let settings = output.settings.as_deref().ok_or(NOT_INSTALLED)?;
    let address = address().ok_or("The THX service is not running")?;
    let mut client = match Client::connect(&address) {
        Ok(client) if client.is_for(settings) => client,
        Err(problem) if !problem.contains("Cannot get state") => return Err(problem),
        // It only knows a device once somebody told it of one. THX's helper does so when one becomes the usual output.
        _ => {
            service::use_output(&output.id, settings)?;
            Client::connect(&address)?
        }
    };
    let usual = if sound.gains.is_none() { usual_gains(Path::new(settings), sound) } else { None };
    client.apply(sound, usual.as_deref())
}

pub const NOT_INSTALLED: &str = "THX Spatial Audio is not installed for this headset";

/// Where the service listens. It is another place each time the service starts.
fn address() -> Option<String> {
    let mut text = [0_u16; 128];
    let mut size = size_of_val(&text) as u32;
    let (key, name) = (w!(r"SOFTWARE\THX\Discovery"), w!("thx:sa:service"));
    let data = Some(text.as_mut_ptr().cast());
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ, None, data, Some(&mut size)) }.ok().ok()?;
    let text = String::from_utf16_lossy(&text[..size as usize / 2]);
    Some(text.trim_end_matches('\0').to_owned()).filter(|address| !address.is_empty())
}

/// Sets the effects for the microphone.
pub fn apply_microphone(input: &Endpoint, microphone: &Microphone) -> Result<()> {
    service::set_microphone(&input.id, &parameters(microphone), microphone.gains().map(f32::from))
}

/// The numbers of the microphone's effects, each with its value.
fn parameters(microphone: &Microphone) -> Vec<(u32, f32)> {
    let mut parameters = vec![(2, f32::from(u8::from(microphone.gate))), (3, microphone.gate_below.into())];
    let levels = [(6, microphone.noise_reduction), (10, microphone.clarity), (14, microphone.normalization)];
    for (number, level) in levels {
        parameters.extend([(number, f32::from(u8::from(level.on))), (number + 1, level.level.into())]);
    }
    // The equalizer needs to be on also for those that are none, because it is what puts back the zeros.
    parameters.push((8, 1.0));
    parameters
}

/// What is in the files next to the settings of a headset, one for each mode, with or without surround.
fn presets(settings: &Path, surround: bool) -> impl Iterator<Item = Json> {
    let start = if surround { "thx-headphones-spatial-" } else { "thx-headphones-stereo-" };
    let files = settings.parent().and_then(|folder| std::fs::read_dir(folder).ok());
    files.into_iter().flatten().filter_map(move |file| {
        let file = file.ok()?;
        if !file.file_name().to_string_lossy().starts_with(start) {
            return None;
        }
        Json::read(std::fs::read_to_string(file.path()).ok()?.trim_start_matches('\u{feff}'))
    })
}

/// The modes that are installed for a headset: the name of each, and what people call it.
pub fn modes(settings: &Path) -> BTreeMap<String, String> {
    let name = |mode: Json| mode.get("presetName").text().map(str::to_owned);
    presets(settings, true).filter_map(name).map(|name| (name.clone(), label(&name))).collect()
}

/// The equalizer that comes with a mode.
fn usual_gains(settings: &Path, sound: &Sound) -> Option<Vec<f64>> {
    let find = |surround| {
        let mode = presets(settings, surround).find(|mode| mode.get("presetName").text() == Some(&sound.mode))?;
        mode.get("eqCurve").list().iter().map(Json::number).collect::<Option<Vec<_>>>()
    };
    // There are fewer without surround.
    find(sound.surround).or_else(|| find(true)).filter(|gains| gains.len() == 31)
}

/// A mode's name in words. Those for games are called `ApexLegends_imm`, for example.
pub fn label(mode: &str) -> String {
    let (game, kind) = match mode.rsplit_once('_') {
        Some((game, "imm")) => (game, "immersive"),
        Some((game, "cmm")) => (game, "competitive"),
        Some((game, "esp")) => (game, "esports"),
        _ => return mode.trim_end_matches(" Mode").to_owned(),
    };
    let game = match game {
        "CSGO" => "CounterStrike_GO",
        "CSGO2" => "CounterStrike2",
        game => game,
    };
    let mut words = String::new();
    let mut before = ' ';
    for letter in game.replace('_', " ").chars() {
        let starts = letter.is_uppercase() && before.is_lowercase()
            || letter.is_ascii_digit() && before.is_lowercase()
            || letter.is_uppercase() && before.is_ascii_digit();
        if starts {
            words.push(' ');
        }
        words.push(letter);
        before = letter;
    }
    format!("{words} ({kind})")
}

/// A name for a Windows function.
fn wide<const SIZE: usize>(text: &str) -> Result<[u16; SIZE]> {
    let mut wide = [0; SIZE];
    let text = HSTRING::from(text);
    if text.len() >= SIZE {
        return Err(format!("\"{text}\" is too long"));
    }
    wide[..text.len()].copy_from_slice(&text);
    Ok(wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_slider_moves_three_ranges() {
        let curve = curve(&[1, 2, 3, 4, 5, 6, 7, 8, 9, -12]);
        assert_eq!(curve.len(), 31);
        assert_eq!(curve[..7], [0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
        assert_eq!(curve[27..], [9.0, -12.0, -12.0, -12.0]);
    }

    #[test]
    fn each_mode_has_its_own_equalizer() {
        let folder = std::env::temp_dir().join(format!("synapse-rs modes {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |file: &str, name: &str, gain: i8| {
            let gains = vec![gain.to_string(); 31].join(",");
            let text = format!("{{\"presetName\":\"{name}\",\"eqCurve\":[{gains}]}}");
            std::fs::write(folder.join(file), text).unwrap();
        };
        write("thx-headphones-spatial-game-mode-V3.json", "Game Mode", 1);
        write("thx-headphones-stereo-game-mode-V3.json", "Game Mode", 2);
        write("thx-headphones-spatial-a_imm-V3.json", "A_imm", 3);
        write("thx-speakers-spatial-b-V3.json", "B", 4);
        let settings = folder.join("thx_spatial.conf.json");
        let mut sound = Sound::of(&HeadsetProfile::default(), "");
        let mut gain = |mode: &str, surround| {
            (sound.mode, sound.surround) = (mode.into(), surround);
            usual_gains(&settings, &sound).map(|gains| gains[30])
        };
        assert_eq!((gain("Game Mode", true), gain("Game Mode", false)), (Some(1.0), Some(2.0)));
        assert_eq!((gain("A_imm", true), gain("A_imm", false), gain("B", true)), (Some(3.0), Some(3.0), None));
        let names: Vec<_> = modes(&settings).into_iter().collect();
        assert_eq!(names, [("A_imm".into(), "A (immersive)".into()), ("Game Mode".into(), "Game".into())]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn modes_have_readable_names() {
        assert_eq!(label("Game Mode"), "Game");
        assert_eq!(label("Flat / Live"), "Flat / Live");
        assert_eq!(label("ApexLegends_imm"), "Apex Legends (immersive)");
        assert_eq!(label("Battlefield2042_cmm"), "Battlefield 2042 (competitive)");
        assert_eq!(label("ArmoredCoreVI_FOR_cmm"), "Armored Core VI FOR (competitive)");
    }
}
