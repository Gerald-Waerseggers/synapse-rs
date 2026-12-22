//! Looks after a headset: its own voice in the box in the cable, and the surround sound, the equalizer and the
//! microphone in THX's service.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::audio::{self, Endpoint, Kind};
use crate::crew::Event;
use crate::dac::Dac;
use crate::devices::HeadsetModel;
use crate::settings::{HeadsetProfile, Level, Microphone, Settings, current};
use crate::status::{self, Board};
use crate::thx::{self, Sound};
use crate::{Result, log};

/// How long nothing should change before the headset is told. Sliders send a lot.
const CALM: Duration = Duration::from_millis(100);
/// How many seconds to wait before trying again. After it was plugged in, Windows takes a moment to find all its parts.
const RETRY: [u64; 6] = [1, 2, 4, 10, 30, 60];

pub struct Keeper {
    model: &'static HeadsetModel,
    events: Receiver<Event>,
    board: Arc<Board>,
    settings: Arc<Settings>,
    program: String,
    /// What the headset has, once it was told.
    sidetone: Option<Level>,
    sound: Option<(String, Sound)>,
    microphone: Option<(String, Microphone)>,
    firmware: Option<String>,
    apply_at: Option<Instant>,
    failures: usize,
    /// What went wrong the last time with each part.
    problems: HashMap<&'static str, String>,
}

impl Keeper {
    pub fn new(
        model: &'static HeadsetModel,
        events: Receiver<Event>,
        board: Arc<Board>,
        settings: Arc<Settings>,
    ) -> Self {
        Self {
            model,
            events,
            board,
            settings,
            program: String::new(),
            sidetone: None,
            sound: None,
            microphone: None,
            firmware: None,
            apply_at: Some(Instant::now()),
            failures: 0,
            problems: HashMap::new(),
        }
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
                Some(Event::Devices) => {}
                // Without power the box in the cable forgets what it was told.
                Some(Event::Wake) => self.sidetone = None,
                Some(Event::Sleep(_)) => continue,
                Some(Event::Stop(_)) | None => return,
            }
            (self.apply_at, self.failures) = (Some(Instant::now() + CALM), 0);
        }
    }

    fn profile(&self) -> Option<&HeadsetProfile> {
        let headset = self.settings.headsets.get(self.model.id)?;
        headset.profiles.get(current(&headset.profiles, &headset.profile, &self.program))
    }

    fn apply(&mut self) {
        self.apply_at = None;
        let Some(dac) = Dac::find(self.model) else {
            // It may be another one the next time.
            (self.sidetone, self.sound, self.microphone, self.firmware) = (None, None, None, None);
            return self.board.change(|status| _ = status.headsets.remove(self.model.id));
        };
        if self.firmware.is_none() {
            self.firmware = dac.firmware();
        }
        let mut status = status::Headset { firmware: self.firmware.clone().unwrap_or_default(), ..Default::default() };
        if let Some(profile) = self.profile().cloned() {
            let sound = Sound::of(&profile, &self.program);
            let endpoints = audio::endpoints(self.model);
            let find = |kind| endpoints.iter().find(|endpoint: &&Endpoint| endpoint.kind == kind);
            (status.profile, status.mode) = (profile.name, sound.mode.clone());

            if self.sidetone != Some(profile.sidetone) {
                let result = dac.set_sidetone(profile.sidetone);
                self.sidetone = result.is_ok().then_some(profile.sidetone);
                status.sidetone_problem = self.note("own voice", result);
            }
            status.sound_problem = match find(Kind::Game) {
                None => "Windows does not have the headset's game output".into(),
                Some(output) if self.sound.as_ref().is_some_and(|(id, last)| *id == output.id && *last == sound) => {
                    String::new()
                }
                Some(output) => {
                    let result = thx::apply(output, &sound);
                    self.sound = result.is_ok().then(|| (output.id.clone(), sound));
                    self.note("sound", result)
                }
            };
            let microphone = profile.microphone;
            status.microphone_problem = match find(Kind::Microphone) {
                None => "Windows does not have the headset's microphone".into(),
                Some(input) if !input.has_thx => thx::NOT_INSTALLED.into(),
                Some(input)
                    if self.microphone.as_ref().is_some_and(|(id, last)| *id == input.id && *last == microphone) =>
                {
                    String::new()
                }
                Some(input) => {
                    let result = thx::apply_microphone(input, &microphone);
                    self.microphone = result.is_ok().then(|| (input.id.clone(), microphone));
                    self.note("microphone", result)
                }
            };
            let problems = [&status.sidetone_problem, &status.sound_problem, &status.microphone_problem];
            if problems.iter().any(|problem| !problem.is_empty()) {
                self.apply_at = Some(Instant::now() + Duration::from_secs(RETRY[self.failures.min(RETRY.len() - 1)]));
                self.failures += 1;
            }
        }
        self.board.change(|all| _ = all.headsets.insert(self.model.id.into(), status));
    }

    /// Returns the problem, and logs it if it is a new one.
    fn note(&mut self, what: &'static str, result: Result<()>) -> String {
        let problem = result.err().unwrap_or_default();
        let before = self.problems.insert(what, problem.clone()).unwrap_or_default();
        if !problem.is_empty() && problem != before {
            log(&format!("{}, {what}: {problem}", self.model.name));
        }
        problem
    }
}
