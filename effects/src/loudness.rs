//! What goes by how loud something is: the gate, the normalization, and what keeps loud sounds from being cut off.

/// How many frames are looked at together.
const STEP: usize = 16;
/// How many of these steps the limiter sees in advance.
const AHEAD: usize = 4;
/// The delay that comes from that, in frames.
pub const DELAY: usize = STEP * AHEAD;

pub fn to_db(value: f32) -> f32 {
    20.0 * value.max(1e-9).log10()
}

pub fn from_db(value: f32) -> f32 {
    10_f32.powf(value / 20.0)
}

/// How much of the way something goes in one step, if it is to take so many seconds for most of it.
fn pace(seconds: f32, steps: usize, rate: f32) -> f32 {
    1.0 - (-(steps as f32) / (seconds * rate)).exp()
}

fn loudest(frames: &[f32]) -> f32 {
    frames.iter().fold(0.0, |most, sample| most.max(sample.abs()))
}

/// Multiplies all frames, going evenly from one gain to the next.
fn turn(frames: &mut [f32], channels: usize, from: f32, to: f32) {
    if from == 1.0 && to == 1.0 {
        return;
    }
    let count = (frames.len() / channels) as f32;
    for (index, frame) in frames.chunks_exact_mut(channels).enumerate() {
        let gain = from + (to - from) * (index + 1) as f32 / count;
        frame.iter_mut().for_each(|sample| *sample *= gain);
    }
}

/// Is silent while nothing is louder than a limit.
pub struct Gate {
    channels: usize,
    rate: f32,
    level: f32,
    /// How many frames it stays open for.
    open_for: usize,
    gain: f32,
}

impl Gate {
    pub fn new(rate: f32, channels: usize) -> Self {
        Self { channels, rate, level: 0.0, open_for: 0, gain: 1.0 }
    }

    /// The limit is in dB. Without one everything goes through.
    pub fn process(&mut self, samples: &mut [f32], limit: Option<f32>) {
        for part in samples.chunks_mut(STEP * self.channels) {
            let count = part.len() / self.channels;
            self.level = loudest(part).max(self.level * (1.0 - pace(0.02, count, self.rate)));
            let level = to_db(self.level);
            self.open_for = self.open_for.saturating_sub(count);
            // It closes later than it opens, or it would flutter.
            if limit.is_none_or(|limit| level > limit || self.open_for > 0 && level > limit - 6.0) {
                self.open_for = (0.25 * self.rate) as usize;
            }
            let (goal, seconds) = if self.open_for > 0 { (1.0, 0.002) } else { (0.0, 0.06) };
            let mut next = self.gain + (goal - self.gain) * pace(seconds, count, self.rate);
            if (goal - next).abs() < 1e-3 {
                next = goal;
            }
            turn(part, self.channels, self.gain, next);
            self.gain = next;
        }
    }

    pub fn is_open(&self) -> bool {
        self.gain == 1.0
    }
}

/// Makes quiet things louder and loud ones quieter.
pub struct Leveler {
    channels: usize,
    rate: f32,
    /// The average of the squares.
    power: f32,
    /// In dB.
    gain: f32,
}

/// What everything comes closer to, in dB.
const MIDDLE: f32 = -20.0;
/// Something as quiet as this is only noise, and stays as it is.
const NOISE: f32 = -75.0;
/// The most that the gain can be, in dB.
const MOST: f32 = 16.0;

impl Leveler {
    pub fn new(rate: f32, channels: usize) -> Self {
        Self { channels, rate, power: 0.0, gain: 0.0 }
    }

    /// The strength goes from 0 to 1.
    pub fn process(&mut self, samples: &mut [f32], strength: f32) {
        for part in samples.chunks_mut(STEP * self.channels) {
            let count = part.len() / self.channels;
            let power = part.iter().map(|sample| sample * sample).sum::<f32>() / part.len() as f32;
            // It notices loud things at once, and forgets them slowly.
            let seconds = if power > self.power { 0.03 } else { 0.4 };
            self.power += (power - self.power) * pace(seconds, count, self.rate);
            if !self.power.is_finite() {
                self.power = 0.0;
            }
            let level = 10.0 * self.power.max(1e-18).log10();
            let wish = (0.6 * (MIDDLE - level)).clamp(-MOST, MOST);
            // Between the noise and 10 dB more it comes in little by little.
            let goal = strength * if wish > 0.0 { wish * ((level - NOISE) / 10.0).clamp(0.0, 1.0) } else { wish };
            let seconds = if goal < self.gain { 0.02 } else { 0.5 };
            let next = self.gain + (goal - self.gain) * pace(seconds, count, self.rate);
            turn(part, self.channels, from_db(self.gain), from_db(next));
            self.gain = next;
        }
    }

    pub fn is_idle(&self) -> bool {
        self.gain.abs() < 0.01
    }
}

/// Turns down what would be too loud for the device, a moment before it comes. So everything comes [`DELAY`] later.
pub struct Limiter {
    channels: usize,
    rate: f32,
    /// The last frames, which have not gone out yet.
    waiting: Vec<f32>,
    /// Where the oldest one is.
    at: usize,
    /// The loudest sample of the step that comes in now.
    loudest: f32,
    /// The gain that each of the last steps needs, the newest one last.
    needs: [f32; AHEAD],
    /// The lowest of them at the last few times.
    lowest: [f32; AHEAD - 1],
    released: f32,
    from: f32,
    to: f32,
}

/// The loudest that a sample can become.
const CEILING: f32 = 0.98;

impl Limiter {
    pub fn new(rate: f32, channels: usize) -> Self {
        Self {
            channels,
            rate,
            waiting: vec![0.0; DELAY * channels],
            at: 0,
            loudest: 0.0,
            needs: [1.0; AHEAD],
            lowest: [1.0; AHEAD - 1],
            released: 1.0,
            from: 1.0,
            to: 1.0,
        }
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        for frame in samples.chunks_exact_mut(self.channels) {
            let waiting = &mut self.waiting[self.at * self.channels..][..self.channels];
            let step = self.at % STEP;
            let gain = self.from + (self.to - self.from) * (step + 1) as f32 / STEP as f32;
            for (sample, waiting) in frame.iter_mut().zip(waiting) {
                let new = if sample.is_finite() { *sample } else { 0.0 };
                self.loudest = self.loudest.max(new.abs());
                *sample = (std::mem::replace(waiting, new) * gain).clamp(-1.0, 1.0);
            }
            self.at = (self.at + 1) % DELAY;
            if step + 1 == STEP {
                self.look();
            }
        }
    }

    /// Finds the gain at the end of the step that goes out next.
    fn look(&mut self) {
        let need = if self.loudest > CEILING { CEILING / self.loudest } else { 1.0 };
        self.loudest = 0.0;
        self.needs.rotate_left(1);
        self.needs[AHEAD - 1] = need;
        let lowest = self.needs.iter().copied().fold(1.0, f32::min);
        // Down at once, and up again slowly.
        self.released += (1.0 - self.released) * pace(0.08, STEP, self.rate);
        self.released = self.released.min(lowest);
        if self.released > 0.9999 {
            self.released = 1.0;
        }
        self.lowest.rotate_left(1);
        self.lowest[AHEAD - 2] = self.released;
        // The average makes it go down evenly. A step goes out only once all of these have seen it.
        (self.from, self.to) = (self.to, self.lowest.iter().sum::<f32>() / self.lowest.len() as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// A tone with a frame for each channel, so loud in dB.
    fn tone(level: f32, frames: usize, channels: usize) -> Vec<f32> {
        let sample = |index: usize| (std::f32::consts::TAU * 440.0 * index as f32 / RATE).sin() * from_db(level);
        (0..frames).flat_map(|index| vec![sample(index); channels]).collect()
    }

    /// How loud the last part is, in dB.
    fn end(samples: &[f32]) -> f32 {
        to_db(loudest(&samples[samples.len() - 4800..]))
    }

    #[test]
    fn the_gate_opens_only_for_loud_sounds() {
        let mut gate = Gate::new(RATE, 2);
        let limit = Some(-40.0);
        let mut quiet = tone(-50.0, 48_000, 2);
        gate.process(&mut quiet, limit);
        assert_eq!(loudest(&quiet[quiet.len() - 4800..]), 0.0);
        let mut loud = tone(-30.0, 4800, 2);
        let before = loud.clone();
        gate.process(&mut loud, limit);
        // It is open after 20 ms.
        assert!(gate.is_open());
        assert_eq!(loud[1920..], before[1920..]);
        // A short pause does not close it.
        let mut pause = tone(-50.0, 4800, 2);
        gate.process(&mut pause, limit);
        assert!(gate.is_open());
        let mut quiet = tone(-50.0, 48_000, 2);
        gate.process(&mut quiet, None);
        assert_eq!(quiet, tone(-50.0, 48_000, 2));
    }

    #[test]
    fn normalization_brings_levels_closer() {
        let after = |level: f32, strength: f32| {
            let mut samples = tone(level, 144_000, 2);
            Leveler::new(RATE, 2).process(&mut samples, strength);
            end(&samples) - level
        };
        assert!(after(-50.0, 1.0) > 12.0, "{}", after(-50.0, 1.0));
        assert!((after(-50.0, 0.5) - after(-50.0, 1.0) / 2.0).abs() < 0.5);
        assert!(after(-3.0, 1.0) < -6.0, "{}", after(-3.0, 1.0));
        // Neither noise nor the middle.
        assert!(after(-90.0, 1.0).abs() < 0.1);
        assert!(after(-17.0, 1.0).abs() < 2.0);
        assert!(after(-50.0, 0.0).abs() < 0.01);
    }

    #[test]
    fn nothing_gets_too_loud() {
        for channels in [1, 2, 8] {
            for level in [2.0, 12.0, 24.0] {
                let mut samples = tone(-20.0, 1000, channels);
                samples.extend(tone(level, 5000, channels));
                samples.extend(tone(-20.0, 48_000, channels));
                let before = samples.clone();
                let mut limiter = Limiter::new(RATE, channels);
                // Windows does not always hand over as much.
                for (index, part) in samples.chunks_mut(channels * 441).enumerate() {
                    let half = part.len() / channels / 2 * channels * (index % 2);
                    let (first, second) = part.split_at_mut(half);
                    limiter.process(first);
                    limiter.process(second);
                }
                let most = loudest(&samples);
                assert!((0.8..=CEILING + 1e-4).contains(&most), "{most} at {level}");
                // Before and long after, it only comes later.
                let (delay, frame) = (DELAY * channels, channels);
                assert_eq!(samples[delay..900 * frame], before[..900 * frame - delay]);
                let last = samples.len() - 4800 * frame;
                assert_eq!(samples[last..], before[last - delay..before.len() - delay]);
            }
        }
    }

    #[test]
    fn something_broken_does_not_stay() {
        let mut limiter = Limiter::new(RATE, 1);
        let mut samples = vec![f32::NAN, f32::INFINITY, -f32::INFINITY];
        samples.extend(tone(-6.0, 9600, 1));
        limiter.process(&mut samples);
        assert!(samples.iter().all(|sample| sample.is_finite()));
        assert!((end(&samples) + 6.0).abs() < 0.1);
    }
}
