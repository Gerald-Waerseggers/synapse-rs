//! Takes steady noise, such as that of a fan, out of a voice.
//!
//! It splits the sound into short pieces and each of them into its tones. What is there all the time is noise. Tones
//! that are hardly louder than that are turned down.

use std::f32::consts::{PI, TAU};

/// A tone as a complex number.
type Tone = (f32, f32);

/// Splits a piece into its tones and puts it together again, with the fast Fourier transform.
struct Splitter {
    /// Where each sample goes at first.
    order: Vec<usize>,
    turns: Vec<Tone>,
}

impl Splitter {
    /// The size is a power of two.
    fn new(size: usize) -> Self {
        let bits = size.trailing_zeros();
        let order = (0..size).map(|index| index.reverse_bits() >> (usize::BITS - bits)).collect();
        let turn = |index: usize| (-TAU * index as f32 / size as f32).sin_cos();
        let turns = (0..size / 2).map(|index| (turn(index).1, turn(index).0)).collect();
        Self { order, turns }
    }

    fn split(&self, data: &mut [Tone]) {
        for (index, &other) in self.order.iter().enumerate() {
            if index < other {
                data.swap(index, other);
            }
        }
        let size = data.len();
        let mut half = 1;
        while half < size {
            let stride = size / (2 * half);
            for block in data.chunks_exact_mut(2 * half) {
                let (low, high) = block.split_at_mut(half);
                for ((low, high), turn) in low.iter_mut().zip(high).zip(self.turns.iter().step_by(stride)) {
                    let turned = (high.0 * turn.0 - high.1 * turn.1, high.0 * turn.1 + high.1 * turn.0);
                    (*low, *high) = ((low.0 + turned.0, low.1 + turned.1), (low.0 - turned.0, low.1 - turned.1));
                }
            }
            half *= 2;
        }
    }

    /// The other way round.
    fn join(&self, data: &mut [Tone]) {
        data.iter_mut().for_each(|tone| tone.1 = -tone.1);
        self.split(data);
        let share = 1.0 / data.len() as f32;
        data.iter_mut().for_each(|tone| *tone = (tone.0 * share, -tone.1 * share));
    }
}

/// What is known about one tone.
#[derive(Clone, Copy, Default)]
struct Band {
    noise: f32,
    /// How strong it was lately, without the ups and downs.
    smooth: f32,
    /// The lowest of that in this while, and in the one before.
    lowest: f32,
    lowest_before: f32,
    /// How likely it is more than noise.
    voice: f32,
    /// What was left of it the last time, compared to the noise.
    left: f32,
    gain: f32,
}

struct Channel {
    /// What came in last, a whole piece.
    input: Vec<f32>,
    /// What still has to go out, of which the last half waits for the next piece.
    output: Vec<f32>,
    bands: Vec<Band>,
}

pub struct Denoiser {
    size: usize,
    splitter: Splitter,
    window: Vec<f32>,
    channels: Vec<Channel>,
    /// How far the next piece is filled.
    at: usize,
    pieces: usize,
    data: Vec<Tone>,
    powers: Vec<f32>,
}

/// How many pieces belong to one while, about 0.8 s.
const WHILE: usize = 150;

impl Denoiser {
    pub fn new(rate: f32, channels: usize) -> Self {
        // About 10 ms.
        let size = ((rate / 94.0) as usize).next_power_of_two().clamp(128, 2048);
        let window = (0..size).map(|index| (PI * (index as f32 + 0.5) / size as f32).sin()).collect();
        let channel = || Channel {
            input: vec![0.0; size],
            output: vec![0.0; size],
            bands: vec![Band { gain: 1.0, ..Band::default() }; size / 2 + 1],
        };
        Self {
            size,
            splitter: Splitter::new(size),
            window,
            channels: (0..channels).map(|_| channel()).collect(),
            at: 0,
            pieces: 0,
            data: vec![(0.0, 0.0); size],
            powers: vec![0.0; size / 2 + 1],
        }
    }

    /// How many frames later everything comes.
    pub fn delay(&self) -> usize {
        self.size
    }

    /// Forgets everything.
    pub fn reset(&mut self) {
        for channel in &mut self.channels {
            channel.input.fill(0.0);
            channel.output.fill(0.0);
            channel.bands.fill(Band { gain: 1.0, ..Band::default() });
        }
        (self.at, self.pieces) = (0, 0);
    }

    /// Turns noise down by up to so many dB.
    pub fn process(&mut self, samples: &mut [f32], depth: f32) {
        let half = self.size / 2;
        let floor = 10_f32.powf(-depth / 20.0);
        let count = self.channels.len();
        for frame in samples.chunks_exact_mut(count) {
            for (sample, channel) in frame.iter_mut().zip(&mut self.channels) {
                channel.input[half + self.at] = if sample.is_finite() { *sample } else { 0.0 };
                *sample = channel.output[self.at];
            }
            self.at += 1;
            if self.at == half {
                self.at = 0;
                for index in 0..count {
                    self.piece(index, floor);
                }
                self.pieces += 1;
            }
        }
    }

    fn piece(&mut self, index: usize, floor: f32) {
        let half = self.size / 2;
        let channel = &mut self.channels[index];
        for ((tone, sample), window) in self.data.iter_mut().zip(&channel.input).zip(&self.window) {
            *tone = (sample * window, 0.0);
        }
        channel.input.copy_within(half.., 0);
        self.splitter.split(&mut self.data);

        for (power, tone) in self.powers.iter_mut().zip(&self.data) {
            *power = tone.0 * tone.0 + tone.1 * tone.1 + 1e-12;
        }
        for (band, state) in channel.bands.iter_mut().enumerate() {
            let around = [self.powers[band.saturating_sub(1)], self.powers[band], self.powers[(band + 1).min(half)]];
            let smooth = 0.25 * around[0] + 0.5 * around[1] + 0.25 * around[2];
            state.learn(around[1], smooth, self.pieces);
            state.decide(around[1], floor);
        }
        for band in 0..=half {
            let gain = channel.bands[band].gain;
            self.data[band] = (self.data[band].0 * gain, self.data[band].1 * gain);
            // The upper half mirrors the lower one.
            if band > 0 && band < half {
                self.data[self.size - band] =
                    (self.data[self.size - band].0 * gain, self.data[self.size - band].1 * gain);
            }
        }

        self.splitter.join(&mut self.data);
        channel.output.copy_within(half.., 0);
        channel.output[half..].fill(0.0);
        for ((out, tone), window) in channel.output.iter_mut().zip(&self.data).zip(&self.window) {
            *out += tone.0 * window;
        }
    }
}

impl Band {
    /// Finds out how strong the noise is.
    fn learn(&mut self, power: f32, smooth: f32, pieces: usize) {
        if pieces == 0 {
            (self.noise, self.smooth, self.lowest, self.lowest_before) = (smooth, smooth, smooth, smooth);
        }
        self.smooth += 0.2 * (smooth - self.smooth);
        if pieces % WHILE == WHILE - 1 {
            (self.lowest_before, self.lowest) = (self.lowest, self.smooth);
        }
        self.lowest = self.lowest.min(self.smooth);
        // Noise does not get much stronger than its lowest, but a voice does.
        let is_voice = self.smooth > 5.0 * self.lowest.min(self.lowest_before);
        self.voice += 0.2 * (f32::from(u8::from(is_voice)) - self.voice);
        // It learns faster in the beginning.
        let pace = if pieces < 20 { 0.2 } else { 0.05 };
        self.noise += pace * (1.0 - self.voice) * (power - self.noise);
    }

    /// Finds out how much of it to keep.
    fn decide(&mut self, power: f32, floor: f32) {
        let ratio = power / self.noise.max(1e-12);
        // Going mostly by the last time keeps single tones from popping up.
        let voice = 0.96 * self.left + 0.04 * (ratio - 1.0).max(0.0);
        let keep = voice / (1.0 + voice);
        self.left = keep * keep * ratio;
        self.gain = keep.max(floor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// Noise that is the same each time.
    fn noise(count: usize, level: f32) -> Vec<f32> {
        let mut state = 0x2545_f491_u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        (0..count).map(|_| next() * level).collect()
    }

    fn power(samples: &[f32]) -> f32 {
        10.0 * (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).log10()
    }

    /// Something like a voice: tones that come and go four times a second.
    fn voice(count: usize) -> Vec<f32> {
        let sample = |index: usize| {
            let time = index as f32 / RATE;
            let loud = (TAU * 2.0 * time).sin().max(0.0).powi(2);
            let tones = (1..20).map(|tone| (TAU * 150.0 * tone as f32 * time).sin() / tone as f32);
            0.1 * loud * tones.sum::<f32>()
        };
        (0..count).map(sample).collect()
    }

    #[test]
    fn everything_comes_back_when_nothing_is_taken_away() {
        for channels in [1, 2] {
            let mut denoiser = Denoiser::new(RATE, channels);
            let before = noise(48_000, 0.5);
            let mut after = before.clone();
            for part in after.chunks_mut(441 * channels) {
                denoiser.process(part, 0.0);
            }
            let delay = denoiser.delay() * channels;
            let error = before.iter().zip(&after[delay..]).map(|(one, other)| (one - other).abs());
            assert!(error.fold(0.0, f32::max) < 1e-3);
        }
    }

    #[test]
    fn noise_goes_and_a_voice_stays() {
        let count = 5 * RATE as usize;
        let after = |samples: &[f32], depth| {
            let mut denoiser = Denoiser::new(RATE, 1);
            let mut samples = samples.to_vec();
            denoiser.process(&mut samples, depth);
            samples[denoiser.delay()..].to_vec()
        };
        let noise = noise(count, 0.02);
        let last = 3 * RATE as usize..count - 1024;
        let quieter = |depth| power(&noise[last.clone()]) - power(&after(&noise, depth)[last.clone()]);
        assert!(quieter(24.0) > 18.0, "{}", quieter(24.0));
        assert!((quieter(12.0) - 12.0).abs() < 2.0, "{}", quieter(12.0));

        let voice = voice(count);
        let both: Vec<f32> = voice.iter().zip(&noise).map(|(voice, noise)| voice + noise).collect();
        let clean = after(&both, 24.0);
        assert!((power(&clean[last.clone()]) - power(&voice[last.clone()])).abs() < 1.5);
        // What is left over is closer to the voice than before.
        let error = |samples: &[f32]| {
            let error: Vec<f32> = samples.iter().zip(&voice).map(|(one, voice)| one - voice).collect();
            power(&error[last.clone()])
        };
        assert!(error(&clean) < error(&both) - 5.0, "{} and {}", error(&clean), error(&both));
    }
}
