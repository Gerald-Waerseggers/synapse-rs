//! All effects of an output or a microphone, one after the other.

use synapse_rs::settings::{Bands, HIGHEST_GAIN, Level, Microphone, Sound};

use crate::filter::{BANDS, Filters, Kind, Shape, equalizer};
use crate::loudness::{self, Gate, Leveler, Limiter};
use crate::noise::Denoiser;

/// The equalizer, one filter for the bass, and two for voices.
const FILTERS: usize = BANDS + 3;

/// What the effects are set to, worked out for a certain rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parameters {
    shapes: [Shape; FILTERS],
    /// From 0 to 1.
    normalization: f32,
    /// In dB.
    gate: Option<f32>,
    /// How far noise is turned down, in dB.
    denoise: Option<f32>,
}

/// From 0 to 1.
fn strength(level: Level) -> f32 {
    if level.on { f32::from(level.level.min(100)) / 100.0 } else { 0.0 }
}

impl Parameters {
    pub const NONE: Self = Self { shapes: [Shape::NONE; FILTERS], normalization: 0.0, gate: None, denoise: None };

    pub fn of_sound(sound: &Sound, rate: f32) -> Self {
        let bands = sound.gains().unwrap_or_default();
        let shapes = shapes(&bands, strength(sound.bass_boost), strength(sound.voice_clarity), rate);
        Self { shapes, normalization: strength(sound.normalization), ..Self::NONE }
    }

    pub fn of_microphone(microphone: &Microphone, rate: f32) -> Self {
        Self {
            shapes: shapes(&microphone.gains(), 0.0, strength(microphone.clarity), rate),
            normalization: strength(microphone.normalization),
            gate: microphone.gate.then(|| f32::from(microphone.gate_below.clamp(-80, 0))),
            denoise: Some(30.0 * strength(microphone.noise_reduction)).filter(|depth| *depth > 0.0),
        }
    }
}

fn shapes(bands: &Bands, bass: f32, clarity: f32, rate: f32) -> [Shape; FILTERS] {
    let rate = f64::from(rate);
    let gains = bands.map(|gain| f64::from(gain.clamp(-HIGHEST_GAIN, HIGHEST_GAIN)));
    let (bass, clarity) = (f64::from(bass), f64::from(clarity));
    let mut shapes = [Shape::NONE; FILTERS];
    shapes[..BANDS].copy_from_slice(&equalizer(&gains, rate));
    shapes[BANDS] = Shape::new(Kind::Low, 110.0, 10.0 * bass, 0.8, rate);
    // What makes words clear is around 2 to 4 kHz, and what is below 150 Hz only covers that.
    shapes[BANDS + 1] = Shape::new(Kind::Peak, 2800.0, 9.0 * clarity, 0.7, rate);
    shapes[BANDS + 2] = Shape::new(Kind::Low, 150.0, -10.0 * clarity, 0.7, rate);
    shapes
}

pub struct Chain {
    channels: usize,
    parameters: Parameters,
    denoiser: Denoiser,
    /// How much of the sound comes from the denoiser, from 0 to 1.
    denoised: f32,
    gate: Gate,
    filters: Filters<FILTERS>,
    leveler: Leveler,
    limiter: Limiter,
    /// How much of the sound has gone through all of this, from 0 to 1. At 0 it is exactly as it came in.
    active: f32,
    /// For the sound as it came in.
    before: Vec<f32>,
    /// How much goes with one frame when something is faded in or out.
    fade: f32,
}

/// How many frames are done at once. There is space for no more.
const MOST: usize = 480;

impl Chain {
    pub fn new(rate: f32, channels: usize) -> Self {
        Self {
            channels,
            parameters: Parameters::NONE,
            denoiser: Denoiser::new(rate, channels),
            denoised: 0.0,
            gate: Gate::new(rate, channels),
            filters: Filters::new(channels),
            leveler: Leveler::new(rate, channels),
            limiter: Limiter::new(rate, channels),
            active: 0.0,
            before: vec![0.0; MOST * channels],
            fade: 1.0 / (0.01 * rate),
        }
    }

    /// Takes over what is set now. It comes in smoothly.
    pub fn set(&mut self, parameters: &Parameters) {
        self.parameters = *parameters;
        self.filters.set(parameters.shapes);
    }

    fn is_idle(&self) -> bool {
        let Parameters { normalization, gate, denoise, .. } = self.parameters;
        let is_off = normalization == 0.0 && gate.is_none() && denoise.is_none();
        is_off && self.filters.is_idle() && self.gate.is_open() && self.leveler.is_idle() && self.denoised == 0.0
    }

    /// How many frames later everything comes.
    pub fn delay(&self) -> usize {
        match (self.active > 0.0, self.denoised > 0.0) {
            (false, _) => 0,
            (true, false) => loudness::DELAY,
            (true, true) => loudness::DELAY + self.denoiser.delay(),
        }
    }

    /// The samples of all channels come in turns.
    pub fn process(&mut self, samples: &mut [f32]) {
        for part in samples.chunks_mut(MOST * self.channels) {
            self.part(part);
        }
    }

    fn part(&mut self, samples: &mut [f32]) {
        let goal = if self.is_idle() { 0.0 } else { 1.0 };
        let before = &mut self.before[..samples.len()];
        before.copy_from_slice(samples);

        let denoise = self.parameters.denoise;
        if denoise.is_some() || self.denoised > 0.0 {
            self.denoiser.process(samples, denoise.unwrap_or_default());
            self.denoised = fade(samples, before, self.channels, self.denoised, denoise.is_some(), self.fade);
            if self.denoised == 0.0 {
                self.denoiser.reset();
            }
        }
        if goal == 0.0 {
            self.filters.skip(samples);
        } else {
            self.gate.process(samples, self.parameters.gate);
            self.filters.process(samples);
            self.leveler.process(samples, self.parameters.normalization);
        }
        // It always runs, because it has to know what came before.
        self.limiter.process(samples);
        self.active = fade(samples, before, self.channels, self.active, goal == 1.0, self.fade);
    }
}

/// Goes from the sound as it was before to this one, or back. Returns how far it got.
fn fade(samples: &mut [f32], before: &[f32], channels: usize, from: f32, is_on: bool, pace: f32) -> f32 {
    let mut share = from;
    for (frame, before) in samples.chunks_exact_mut(channels).zip(before.chunks_exact(channels)) {
        share = if is_on { (share + pace).min(1.0) } else { (share - pace).max(0.0) };
        if share < 1.0 {
            for (sample, before) in frame.iter_mut().zip(before) {
                *sample = if share == 0.0 { *before } else { before + (*sample - before) * share };
            }
        }
    }
    share
}

#[cfg(test)]
mod tests {
    use super::*;
    use synapse_rs::settings::{FREQUENCIES, SoundEqualizer, VoiceEqualizer};

    const RATE: f32 = 48_000.0;

    fn tone(frequency: f32, level: f32, frames: usize) -> Vec<f32> {
        let sample = |index: usize| (std::f32::consts::TAU * frequency * index as f32 / RATE).sin();
        (0..frames).flat_map(|index| [sample(index) * loudness::from_db(level); 2]).collect()
    }

    /// How much louder or quieter a tone comes out, in dB.
    fn change(parameters: &Parameters, frequency: f32, level: f32) -> f32 {
        let mut chain = Chain::new(RATE, 2);
        chain.set(parameters);
        let before = tone(frequency, level, 96_000);
        let mut after = before.clone();
        after.chunks_mut(960).for_each(|part| chain.process(part));
        let power = |samples: &[f32]| samples[96_000..].iter().map(|sample| sample * sample).sum::<f32>();
        10.0 * (power(&after) / power(&before)).log10()
    }

    fn flat() -> Sound {
        Sound { equalizer: SoundEqualizer::Flat, ..Default::default() }
    }

    fn on(level: u8) -> Level {
        Level { on: true, level }
    }

    #[test]
    fn every_range_comes_out_as_it_was_set() {
        let bands = [6, -6, 3, -3, 9, -9, 0, 1, -12, 12];
        let sound = Sound { equalizer: SoundEqualizer::Custom, bands, ..Default::default() };
        let parameters = Parameters::of_sound(&sound, RATE);
        let microphone = Microphone { equalizer: VoiceEqualizer::Custom, bands, ..Default::default() };
        assert_eq!(parameters, Parameters::of_microphone(&microphone, RATE));
        for (frequency, gain) in FREQUENCIES.into_iter().zip(bands) {
            let change = change(&parameters, frequency.into(), -40.0);
            assert!((change - f32::from(gain)).abs() < 0.3, "{change} instead of {gain} at {frequency}");
        }
    }

    #[test]
    fn the_effects_do_what_their_names_say() {
        let bass = Parameters::of_sound(&Sound { bass_boost: on(100), ..flat() }, RATE);
        assert!((8.0..11.0).contains(&change(&bass, 31.0, -40.0)));
        assert!(change(&bass, 1000.0, -40.0).abs() < 0.5);
        let clarity = Parameters::of_sound(&Sound { voice_clarity: on(100), ..flat() }, RATE);
        assert!((7.0..10.0).contains(&change(&clarity, 2800.0, -40.0)));
        assert!(change(&clarity, 40.0, -40.0) < -7.0);
        let normalization = Parameters::of_sound(&Sound { normalization: on(100), ..flat() }, RATE);
        assert!(change(&normalization, 1000.0, -50.0) > 12.0);
        assert!(change(&normalization, 1000.0, -3.0) < -6.0);
        // Half of it does about half as much.
        let bass = Parameters::of_sound(&Sound { bass_boost: on(50), ..flat() }, RATE);
        assert!((4.0..6.0).contains(&change(&bass, 31.0, -40.0)));
    }

    #[test]
    fn without_effects_nothing_changes_at_all() {
        let off = Sound { bass_boost: Level { on: false, level: 100 }, ..flat() };
        assert_eq!(Parameters::of_sound(&off, RATE), Parameters::NONE);
        assert_eq!(Parameters::of_microphone(&Microphone::default(), RATE), Parameters::NONE);
        let mut chain = Chain::new(RATE, 2);
        let before = tone(440.0, 0.0, 9600);
        let mut after = before.clone();
        after.chunks_mut(882).for_each(|part| chain.process(part));
        assert_eq!(after, before);
        assert_eq!(chain.delay(), 0);

        // The same again after something was on for a while.
        chain.set(&Parameters::of_sound(&Sound { bass_boost: on(100), normalization: on(50), ..flat() }, RATE));
        tone(440.0, -10.0, 9600).chunks_mut(960).for_each(|part| chain.process(part));
        assert_eq!(chain.delay(), loudness::DELAY);
        chain.set(&Parameters::NONE);
        tone(440.0, -10.0, 240_000).chunks_mut(960).for_each(|part| chain.process(part));
        let mut after = before.clone();
        after.chunks_mut(960).for_each(|part| chain.process(part));
        assert_eq!(after, before);
    }

    #[test]
    fn switching_something_does_not_click() {
        let mut chain = Chain::new(RATE, 2);
        let mut samples = tone(200.0, -12.0, 96_000);
        let steepest =
            |samples: &[f32]| samples.windows(3).map(|three| (three[2] - three[0]).abs()).fold(0_f32, f32::max);
        let usual = steepest(&samples);
        let louder = Sound { bass_boost: on(60), voice_clarity: on(40), ..flat() };
        for (index, part) in samples.chunks_mut(960).enumerate() {
            match index {
                30 => chain.set(&Parameters::of_sound(&louder, RATE)),
                60 => chain.set(&Parameters::NONE),
                _ => {}
            }
            chain.process(part);
        }
        assert!(steepest(&samples) < 2.0 * usual, "{} and {usual}", steepest(&samples));
    }

    #[test]
    fn a_microphone_is_silent_until_somebody_talks() {
        let microphone = Microphone { gate: true, gate_below: -40, noise_reduction: on(60), ..Default::default() };
        let parameters = Parameters::of_microphone(&microphone, RATE);
        assert!(change(&parameters, 300.0, -60.0) < -100.0);
        let mut chain = Chain::new(RATE, 2);
        chain.set(&parameters);
        tone(300.0, -60.0, 48_000).chunks_mut(960).for_each(|part| chain.process(part));
        let mut voice = tone(300.0, -20.0, 9600);
        voice.chunks_mut(960).for_each(|part| chain.process(part));
        let loudest = voice[9600..].iter().fold(0_f32, |most, sample| most.max(sample.abs()));
        assert!((loudness::to_db(loudest) + 20.0).abs() < 2.0, "{}", loudness::to_db(loudest));
    }

    /// Prints how much of a processor all effects take: `cargo test --release -p synapse-rs-effects -- --ignored --nocapture`
    #[test]
    #[ignore = "only measures"]
    fn how_long_it_takes() {
        let microphone = Microphone {
            gate: true,
            noise_reduction: on(80),
            clarity: on(50),
            normalization: on(50),
            equalizer: VoiceEqualizer::Broadcast,
            ..Default::default()
        };
        let all = Sound { bass_boost: on(50), normalization: on(50), voice_clarity: on(50), ..Default::default() };
        for (name, parameters) in [
            ("nothing", Parameters::NONE),
            ("sound", Parameters::of_sound(&all, RATE)),
            ("microphone", Parameters::of_microphone(&microphone, RATE)),
        ] {
            let mut chain = Chain::new(RATE, 2);
            chain.set(&parameters);
            let mut samples = tone(440.0, -20.0, 48_000 * 20);
            let start = std::time::Instant::now();
            samples.chunks_mut(960).for_each(|part| chain.process(part));
            println!("{name}: {:.3} % of one processor", start.elapsed().as_secs_f64() / 20.0 * 100.0);
        }
    }
}
