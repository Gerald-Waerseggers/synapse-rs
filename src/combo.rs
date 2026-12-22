//! Looks after an output and a microphone that somebody put together, whatever devices they belong to.
//!
//! Such devices only play and record. So Windows has to do the rest: the surround sound comes from [`sonic`], the
//! equalizer and the other effects from [`effects`], and your own voice from [`hear`].
//!
//! [`hear`]: crate::hear

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::audio::{self, Endpoint, Found, Kind};
use crate::crew::Event;
use crate::hear::{Hearing, Voice};
use crate::settings::{Headset, HeadsetProfile, Level, Parts, Settings, current};
use crate::status::{self, Board};
use crate::{Result, effects, log, sonic};

/// How long nothing should change before the devices are told. Sliders send a lot.
const CALM: Duration = Duration::from_millis(100);
/// How many seconds to wait before trying again. After it was plugged in, Windows takes a moment to find all its parts.
const RETRY: [u64; 6] = [1, 2, 4, 10, 30, 60];
/// How often to look whether your own voice still plays. It ends when the sound of Windows restarts, for example.
const LISTEN: Duration = Duration::from_secs(3);

/// The parts that are there now, in the way in which the parts of a headset are known.
pub fn endpoints(parts: &Parts, found: &[Found]) -> Vec<Endpoint> {
    let output = parts.output.as_ref().and_then(|part| audio::find_part(part, false, found));
    let microphone = parts.microphone.as_ref().and_then(|part| audio::find_part(part, true, found));
    let parts = [(output, Kind::Game), (microphone, Kind::Microphone)];
    let endpoint = |id, kind| Endpoint { id, kind, has_thx: false, settings: None };
    parts.into_iter().filter_map(|(id, kind)| Some(endpoint(id?, kind))).collect()
}

/// How much louder your own voice gets. In the middle it is as loud as the microphone records it.
fn gain(level: Level) -> f32 {
    (f32::from(level.level) / 50.0).powi(2)
}

pub struct Keeper {
    events: Receiver<Event>,
    board: Arc<Board>,
    settings: Arc<Settings>,
    program: String,
    /// What was done for each of them, by its name in the settings.
    combos: BTreeMap<String, Combo>,
    apply_at: Option<Instant>,
    failures: usize,
}

#[derive(Default)]
struct Combo {
    /// The outputs and microphones that were told something.
    told: Vec<String>,
    /// The output with the surround sound that was set there.
    surround: Option<(String, bool)>,
    /// The microphone and the output, for as long as you hear yourself.
    voice: Option<(String, String, Hearing)>,
    /// What went wrong the last time with each part.
    problems: BTreeMap<&'static str, String>,
}

impl Keeper {
    pub fn new(events: Receiver<Event>, board: Arc<Board>, settings: Arc<Settings>) -> Self {
        let apply_at = Some(Instant::now());
        Self { events, board, settings, program: String::new(), combos: BTreeMap::new(), apply_at, failures: 0 }
    }

    pub fn run(mut self) {
        loop {
            let event = match self.apply_at {
                Some(at) => match self.events.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Err(RecvTimeoutError::Timeout) => {
                        self.apply();
                        continue;
                    }
                    event => event.ok(),
                },
                None => self.events.recv().ok(),
            };
            match event {
                Some(Event::Settings { settings, .. }) => self.settings = settings,
                Some(Event::Program(program)) => self.program = program,
                Some(Event::Devices | Event::Wake) => {}
                Some(Event::Sleep(_)) => continue,
                Some(Event::Stop(_)) | None => return,
            }
            (self.apply_at, self.failures) = (Some(Instant::now() + CALM), 0);
        }
    }

    fn apply(&mut self) {
        self.apply_at = None;
        let settings = self.settings.clone();
        let wanted: BTreeMap<&String, (&Headset, &Parts)> =
            settings.headsets.iter().filter_map(|(id, one)| Some((id, (one, one.parts.as_ref()?)))).collect();
        self.combos.retain(|id, combo| {
            let is_wanted = wanted.contains_key(id);
            if !is_wanted {
                combo.let_go_except(&[]);
                self.board.change(|status| _ = status.headsets.remove(id));
            }
            is_wanted
        });
        if wanted.is_empty() {
            return;
        }

        let found = audio::others();
        let (mut is_wrong, mut is_heard) = (false, false);
        for (id, (headset, parts)) in wanted {
            let combo = self.combos.entry(id.clone()).or_default();
            let endpoints = endpoints(parts, &found);
            let profile = headset.profiles.get(current(&headset.profiles, &headset.profile, &self.program));
            let Some(profile) = profile.filter(|_| !endpoints.is_empty()) else {
                // The voice cannot go on without them.
                combo.voice = None;
                self.board.change(|status| _ = status.headsets.remove(id));
                continue;
            };
            let status = combo.apply(&parts.name, profile, &endpoints);
            is_wrong |= [&status.sidetone_problem, &status.sound_problem, &status.microphone_problem]
                .iter()
                .any(|problem| !problem.is_empty());
            is_heard |= combo.voice.is_some();
            self.board.change(|all| _ = all.headsets.insert(id.clone(), status));
        }
        if is_wrong {
            self.apply_at = Some(Instant::now() + Duration::from_secs(RETRY[self.failures.min(RETRY.len() - 1)]));
            self.failures += 1;
        } else if is_heard {
            self.apply_at = Some(Instant::now() + LISTEN);
        }
    }
}

impl Combo {
    fn apply(&mut self, name: &str, profile: &HeadsetProfile, endpoints: &[Endpoint]) -> status::Headset {
        let find = |kind| endpoints.iter().find(|endpoint| endpoint.kind == kind).map(|endpoint| &endpoint.id);
        let (output, microphone) = (find(Kind::Game), find(Kind::Microphone));
        let mut status = status::Headset { name: name.into(), profile: profile.name.clone(), ..Default::default() };

        let used: Vec<String> = [output, microphone].into_iter().flatten().cloned().collect();
        self.let_go_except(&used);
        self.told = used;

        if let Some(output) = output {
            let mut result = effects::write(output, &profile.sound);
            let wish = (output.clone(), profile.surround.on);
            if self.surround.as_ref() != Some(&wish) {
                let surround = sonic::set(output, wish.1);
                self.surround = surround.is_ok().then_some(wish);
                result = surround.and(result);
            }
            if profile.surround.on && self.surround.is_some() {
                status.mode = sonic::NAME.into();
            }
            status.sound_problem = self.note(name, "sound", result);
        }
        if let Some(microphone) = microphone {
            let result = effects::write(microphone, &profile.microphone);
            status.microphone_problem = self.note(name, "microphone", result);
        }
        let result = self.hear(profile.sidetone, microphone.zip(output));
        status.sidetone_problem = self.note(name, "own voice", result);
        status
    }

    /// Leaves everything that is not used any more as Windows has it.
    fn let_go_except(&mut self, used: &[String]) {
        self.told.iter().filter(|id| !used.contains(id)).for_each(|id| effects::forget(id));
        if let Some((output, true)) = self.surround.take_if(|(output, _)| !used.contains(output)) {
            // If it is not there any more, nobody hears it.
            _ = sonic::set(&output, false);
        }
    }

    /// Starts, changes or ends your own voice.
    fn hear(&mut self, sidetone: Level, parts: Option<(&String, &String)>) -> Result<()> {
        let Some((microphone, output)) = parts.filter(|_| sidetone.on) else {
            self.voice = None;
            return Ok(());
        };
        if let Some((_, _, hearing)) = self.voice.take_if(|(_, _, hearing)| hearing.is_over()) {
            // The next time it may work again.
            hearing.end()?;
        }
        match &self.voice {
            Some((from, to, hearing)) if from == microphone && to == output => hearing.set_gain(gain(sidetone)),
            _ => {
                // The old one ends first.
                self.voice = None;
                let hearing = Hearing::start(microphone, output, Voice::Plain, gain(sidetone))?;
                self.voice = Some((microphone.clone(), output.clone(), hearing));
            }
        }
        Ok(())
    }

    /// Returns the problem, and logs it if it is a new one.
    fn note(&mut self, name: &str, what: &'static str, result: Result<()>) -> String {
        let problem = result.err().unwrap_or_default();
        let before = self.problems.insert(what, problem.clone()).unwrap_or_default();
        if !problem.is_empty() && problem != before {
            log(&format!("{name}, {what}: {problem}"));
        }
        problem
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn your_own_voice_can_get_louder_and_quieter() {
        let gain = |level| gain(Level { on: true, level });
        assert_eq!((gain(0), gain(50), gain(100)), (0.0, 1.0, 4.0));
    }
}
