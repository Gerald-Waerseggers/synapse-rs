//! Filters that make some tones louder or quieter, and the equalizer that is made of them.

use std::f64::consts::{SQRT_2, TAU};

use synapse_rs::settings::FREQUENCIES;

/// How a filter mixes what came in last (three numbers) with what went out last (two numbers).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape([f64; 5]);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Only the tones around the frequency.
    Peak,
    /// Everything below it.
    Low,
    /// Everything above it.
    High,
}

impl Shape {
    /// Leaves everything as it is.
    pub const NONE: Self = Self([1.0, 0.0, 0.0, 0.0, 0.0]);

    /// The usual formulas for these, from the "Audio EQ Cookbook" by Robert Bristow-Johnson. The gain is in dB, and a
    /// higher `sharpness` means fewer tones.
    pub fn new(kind: Kind, frequency: f64, gain: f64, sharpness: f64, rate: f64) -> Self {
        // There is nothing above half the rate, and close to it the formulas go wrong.
        if gain == 0.0 || frequency > 0.45 * rate {
            return Self::NONE;
        }
        let a = 10_f64.powf(gain / 40.0);
        let (sin, cos) = (TAU * frequency / rate).sin_cos();
        let alpha = sin / (2.0 * sharpness);
        let (b, a) = match kind {
            Kind::Peak => {
                ([1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a])
            }
            Kind::Low | Kind::High => {
                // Both are mirror images of each other.
                let cos = if kind == Kind::Low { cos } else { -cos };
                let (more, less, root) = (a + 1.0, a - 1.0, 2.0 * a.sqrt() * alpha);
                let b = [a * (more - less * cos + root), 2.0 * a * (less - more * cos), a * (more - less * cos - root)];
                let a = [more + less * cos + root, -2.0 * (less + more * cos), more + less * cos - root];
                let sign = if kind == Kind::Low { 1.0 } else { -1.0 };
                ([b[0], sign * b[1], b[2]], [a[0], sign * a[1], a[2]])
            }
        };
        Self([b[0] / a[0], b[1] / a[0], b[2] / a[0], a[1] / a[0], a[2] / a[0]])
    }

    /// How much louder it makes a tone, in dB.
    pub fn gain_at(&self, frequency: f64, rate: f64) -> f64 {
        let [b0, b1, b2, a1, a2] = self.0;
        let angle = TAU * frequency / rate;
        let size = |first: f64, second: f64, third: f64| {
            let real = first + second * angle.cos() + third * (2.0 * angle).cos();
            let imaginary = second * angle.sin() + third * (2.0 * angle).sin();
            real * real + imaginary * imaginary
        };
        10.0 * (size(b0, b1, b2) / size(1.0, a1, a2)).log10()
    }
}

/// How many ranges of tones the equalizer has.
pub const BANDS: usize = FREQUENCIES.len();

/// Filters that together give each range the gain that was asked for, in dB.
///
/// Each one also changes the ranges next to its own. So what each has to do is found step by step, from what is still
/// missing.
pub fn equalizer(gains: &[f64; BANDS], rate: f64) -> [Shape; BANDS] {
    let design = |own: &[f64; BANDS]| -> [Shape; BANDS] {
        std::array::from_fn(|band| {
            let middle = f64::from(FREQUENCIES[band]);
            // The first and the last one go on to the ends, as the window shows it.
            match band {
                0 => Shape::new(Kind::Low, middle * SQRT_2, own[band], 0.9, rate),
                _ if band == BANDS - 1 => Shape::new(Kind::High, middle / SQRT_2, own[band], 0.9, rate),
                _ => Shape::new(Kind::Peak, middle, own[band], 1.1, rate),
            }
        })
    };
    let mut own = *gains;
    for _ in 0..40 {
        let shapes = design(&own);
        for band in 0..BANDS {
            let middle = f64::from(FREQUENCIES[band]);
            if middle < 0.45 * rate {
                let now: f64 = shapes.iter().map(|shape| shape.gain_at(middle, rate)).sum();
                own[band] = (own[band] + 0.6 * (gains[band] - now)).clamp(-30.0, 30.0);
            }
        }
    }
    design(&own)
}

/// A row of filters. New shapes come in slowly enough not to click.
pub struct Filters<const COUNT: usize> {
    now: [Shape; COUNT],
    goal: [Shape; COUNT],
    channels: usize,
    /// For each filter and channel the last two samples that came in, and the last two that went out.
    past: Vec<[f64; 4]>,
}

/// After how many frames the shapes move on.
const STEP: usize = 32;
/// How much of the way they go each time. They are there after about 20 ms.
const PACE: f64 = 0.15;

impl<const COUNT: usize> Filters<COUNT> {
    pub fn new(channels: usize) -> Self {
        Self { now: [Shape::NONE; COUNT], goal: [Shape::NONE; COUNT], channels, past: vec![[0.0; 4]; COUNT * channels] }
    }

    pub fn set(&mut self, goal: [Shape; COUNT]) {
        self.goal = goal;
    }

    /// Whether they leave everything as it is.
    pub fn is_idle(&self) -> bool {
        self.now == self.goal && self.now.iter().all(|shape| *shape == Shape::NONE)
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        for part in samples.chunks_mut(STEP * self.channels) {
            self.move_on();
            for (shape, past) in self.now.iter().zip(self.past.chunks_mut(self.channels)) {
                for (channel, past) in past.iter_mut().enumerate() {
                    let samples = part[channel..].iter_mut().step_by(self.channels);
                    if *shape == Shape::NONE {
                        remember(samples.map(|sample| f64::from(*sample)), past);
                    } else {
                        run(shape, past, samples);
                    }
                }
            }
        }
    }

    /// Takes note of samples that do not go through here, so that the filters can start any time without a click.
    pub fn skip(&mut self, samples: &[f32]) {
        for past in self.past.chunks_mut(self.channels) {
            for (channel, past) in past.iter_mut().enumerate() {
                remember(samples[channel..].iter().step_by(self.channels).map(|sample| f64::from(*sample)), past);
            }
        }
    }

    fn move_on(&mut self) {
        for (now, goal) in self.now.iter_mut().zip(&self.goal).filter(|(now, goal)| now != goal) {
            let mut is_close = true;
            for (now, goal) in now.0.iter_mut().zip(goal.0) {
                *now += PACE * (goal - *now);
                is_close &= (goal - *now).abs() < 1e-7;
            }
            if is_close {
                *now = *goal;
            }
        }
    }
}

/// While a filter does nothing, what goes out is what came in.
fn remember(samples: impl Iterator<Item = f64>, past: &mut [f64; 4]) {
    for sample in samples {
        *past = [sample, past[0], sample, past[0]];
    }
}

fn run<'a>(shape: &Shape, past: &mut [f64; 4], samples: impl Iterator<Item = &'a mut f32>) {
    let [b0, b1, b2, a1, a2] = shape.0;
    let [mut x1, mut x2, mut y1, mut y2] = *past;
    for sample in samples {
        let x = f64::from(*sample);
        let y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        (x2, x1, y2, y1) = (x1, x, y1, y);
        *sample = y as f32;
    }
    // Processors get slow with numbers that are almost zero, and something broken must not stay forever.
    let clean = |value: f64| if value.is_finite() && value.abs() > 1e-25 { value } else { 0.0 };
    *past = [clean(x1), clean(x2), clean(y1), clean(y2)];
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn total(shapes: &[Shape], frequency: f64, rate: f64) -> f64 {
        shapes.iter().map(|shape| shape.gain_at(frequency, rate)).sum()
    }

    #[test]
    fn the_equalizer_does_what_it_says() {
        let presets = [
            [-3.0, -3.0, -4.0, 0.0, 5.0, 5.0, 4.0, 1.0, 0.0, -1.0],
            [-4.0, 5.0, 5.0, -4.0, -5.0, 4.0, 5.0, 3.0, -4.0, 4.0],
            [6.0, -6.0, 3.0, -3.0, 9.0, -9.0, 0.0, 12.0, 12.0, 12.0],
            [12.0; 10],
            [-12.0; 10],
        ];
        for rate in [44_100.0, RATE, 96_000.0, 192_000.0] {
            for gains in presets {
                let shapes = equalizer(&gains, rate);
                for (band, gain) in gains.iter().enumerate() {
                    let now = total(&shapes, FREQUENCIES[band].into(), rate);
                    assert!((now - gain).abs() < 0.2, "{gains:?} at {rate}: {now} instead of {gain} in {band}");
                }
            }
        }
        // Between and beyond the points nothing sticks out.
        let shapes = equalizer(&[12.0; 10], RATE);
        for frequency in [20.0, 45.0, 90.0, 350.0, 1400.0, 5600.0, 11_000.0, 18_000.0] {
            let now = total(&shapes, frequency, RATE);
            assert!((10.0..12.5).contains(&now), "{now} at {frequency}");
        }
    }

    #[test]
    fn a_microphone_can_have_a_lower_rate() {
        // There is no 8 kHz and no 16 kHz.
        let gains = [0.0, 0.0, 3.0, 0.0, -6.0, 0.0, 6.0, 4.0, 12.0, 12.0];
        let shapes = equalizer(&gains, 16_000.0);
        assert_eq!(shapes[8..], [Shape::NONE; 2]);
        for band in 0..8 {
            assert!((total(&shapes, FREQUENCIES[band].into(), 16_000.0) - gains[band]).abs() < 0.2);
        }
    }

    #[test]
    fn nothing_to_do_changes_nothing() {
        assert_eq!(equalizer(&[0.0; 10], RATE), [Shape::NONE; 10]);
        let mut filters = Filters::<BANDS>::new(2);
        let before: Vec<f32> = (0..960).map(|index| (index as f32 * 0.7).sin() / 3.0).collect();
        let mut after = before.clone();
        filters.process(&mut after);
        assert_eq!(after, before);
        assert!(filters.is_idle());
    }

    #[test]
    fn a_change_does_not_click() {
        let tone = |index: usize| (TAU * 100.0 * index as f64 / RATE).sin() as f32 * 0.25;
        let mut samples: Vec<f32> = (0..9600).map(tone).collect();
        let mut filters = Filters::<1>::new(1);
        filters.process(&mut samples[..4800]);
        filters.set([Shape::new(Kind::Peak, 100.0, 12.0, 1.0, RATE)]);
        filters.process(&mut samples[4800..]);
        let highest = |samples: &[f32]| samples.iter().fold(0_f32, |most, sample| most.max(sample.abs()));
        assert!((highest(&samples[8000..]) - 0.25 * 10_f32.powf(0.6)).abs() < 0.02);
        // The steepest that such a tone can get, and a little more.
        let steepest = samples.windows(2).map(|two| (two[1] - two[0]).abs()).fold(0_f32, f32::max);
        assert!(steepest < 1.1 * (TAU * 100.0 / RATE) as f32, "{steepest}");
    }
}
