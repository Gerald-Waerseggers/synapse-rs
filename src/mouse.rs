//! Looks after a mouse: tells it what its buttons do and how fast the pointer moves, and listens to what it says.
//!
//! The mouse has two memories. One counts now and is empty again when the mouse was off, and the other keeps what is in
//! it. The chosen profile goes to both, so that the mouse is the same without this program and on another PC. That of
//! a program only goes to the first one.

use std::collections::HashMap;
use std::fs::File;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::{Owned, w};

use crate::action::{Action, Click, Doer, Dpi};
use crate::crew::Event;
use crate::devices::{Button, MouseModel, RAZER, Usual};
use crate::hid::{self, Access, Listener};
use crate::razer::{self, Answer, Command, Function, Stages};
use crate::settings::{self, MouseProfile, Settings, current};
use crate::status::{self, Board};
use crate::{host, log};

/// The memory that counts now, and the one that lasts.
const NOW: u8 = 0;
const STORED: u8 = 1;

/// Why the mouse did not do something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It was unplugged.
    Gone,
    /// It sleeps or is switched off.
    Asleep,
    NoAnswer,
    Refused(u8),
}

/// Something that answers messages: a mouse, or a stand-in for tests.
pub trait Ask {
    fn ask(&self, command: Command, content: &[u8]) -> std::result::Result<Vec<u8>, Trouble>;
}

/// The way to a mouse.
pub struct Link {
    device: File,
    transaction: u8,
    /// How long it takes until there is an answer.
    pause: Duration,
}

/// How often a message is sent, and how often to look for the answer.
const SENDS: usize = 10;
const LOOKS: usize = 10;

impl Link {
    pub fn open(model: &MouseModel) -> Option<Self> {
        let path = hid::find(RAZER, model.product, model.messages).into_iter().next()?;
        Self::to(&path, model.transaction, model.wireless)
    }

    /// The way to the input device that takes a mouse's messages.
    pub fn to(path: &str, transaction: u8, wireless: bool) -> Option<Self> {
        let device = hid::open(path, Access::Features).ok()?;
        Some(Self { device, transaction, pause: Duration::from_millis(if wireless { 30 } else { 5 }) })
    }
}

impl Ask for Link {
    fn ask(&self, command: Command, content: &[u8]) -> std::result::Result<Vec<u8>, Trouble> {
        // The settings window may ask at the same time, and could not tell whose answer it gets.
        let _right = Right::take();
        let question = razer::message(self.transaction, command, content);
        // Windows wants the number of the report in front, which is 0.
        let report = [&[0], question.as_slice()].concat();
        for _ in 0..SENDS {
            if !hid::set_feature(&self.device, &report) {
                return Err(Trouble::Gone);
            }
            for _ in 0..LOOKS {
                thread::sleep(self.pause);
                let mut answer = [0; razer::SIZE + 1];
                if !hid::get_feature(&self.device, &mut answer) {
                    return Err(Trouble::Gone);
                }
                let answer = answer.last_chunk().expect("it has one byte more");
                match Answer::read(answer, &question) {
                    Answer::Done(content) => return Ok(content),
                    Answer::Busy => {}
                    // Synapse sent something in between.
                    Answer::Foreign => break,
                    Answer::Asleep => return Err(Trouble::Asleep),
                    Answer::Refused(status) => return Err(Trouble::Refused(status)),
                }
            }
        }
        Err(Trouble::NoAnswer)
    }
}

/// The right to send a message and fetch its answer, which one program has at a time.
struct Right(Option<Owned<HANDLE>>);

impl Right {
    fn take() -> Self {
        let mutex = unsafe { CreateMutexW(None, false, w!(r"Local\synapse-rs mouse")) }.ok();
        // A program that hangs must not stop the others.
        let turn = mutex.map(|mutex| unsafe {
            WaitForSingleObject(mutex, 2000);
            Owned::new(mutex)
        });
        Self(turn)
    }
}

impl Drop for Right {
    fn drop(&mut self) {
        if let Some(mutex) = &self.0 {
            // This fails when it never was this program's turn.
            _ = unsafe { ReleaseMutex(**mutex) };
        }
    }
}

/// One thing that can be set, and how to find out what the mouse has.
struct Setting {
    question: (Command, Vec<u8>),
    order: (Command, Vec<u8>),
    /// The part of an answer that counts, and what it should be.
    read: fn(&[u8]) -> Option<Vec<u8>>,
    value: Vec<u8>,
    /// Whether the mouse changes it by itself, so that it has to be asked each time.
    moves: bool,
}

impl Setting {
    /// Buttons and so on only count when the mouse does not leave everything to Synapse.
    fn normal_mode() -> Self {
        let read = |answer: &[u8]| Some(answer.get(..2)?.to_vec());
        let (question, order) = ((razer::GET_MODE, vec![]), (razer::SET_MODE, vec![0, 0]));
        Self { question, order, read, value: vec![0, 0], moves: false }
    }

    fn polling(per_second: u16) -> Self {
        let pause = (1000 / per_second.max(1)) as u8;
        let read = |answer: &[u8]| Some(answer.get(..1)?.to_vec());
        let order = (razer::SET_POLLING, vec![pause]);
        Self { question: (razer::GET_POLLING, vec![]), order, read, value: vec![pause], moves: false }
    }

    fn button(memory: u8, button: u8, layer: u8, function: Function) -> Self {
        let bytes = |function: Function| [&[function.kind, function.size], function.data.as_slice()].concat();
        let read = |answer: &[u8]| {
            let function = Function::read(answer)?;
            Some([&[function.kind, function.size], function.data.as_slice()].concat())
        };
        Self {
            question: (razer::GET_BUTTON, vec![memory, button, layer]),
            order: (razer::SET_BUTTON, function.content(memory, button, layer).to_vec()),
            read,
            value: bytes(function),
            moves: false,
        }
    }

    /// `active` says whether to go to that step as well. Somebody may have gone to another one with a button.
    fn stages(memory: u8, stages: &Stages, active: bool) -> Self {
        let steps = |answer: &[u8]| Some(Stages::read(answer)?.dpi.iter().flat_map(|dpi| dpi.to_be_bytes()).collect());
        let all = |answer: &[u8]| {
            let stages = Stages::read(answer)?;
            Some(
                [&[stages.active], stages.dpi.iter().flat_map(|dpi| dpi.to_be_bytes()).collect::<Vec<_>>().as_slice()]
                    .concat(),
            )
        };
        let order = stages.message(memory);
        let read: fn(&[u8]) -> Option<Vec<u8>> = if active { all } else { steps };
        let value = read(&order.1).unwrap_or_default();
        // A button may have gone to another step.
        Self { question: (razer::GET_STAGES, vec![memory]), order, read, value, moves: true }
    }

    fn sleep(minutes: u8) -> Self {
        let seconds = (u16::from(minutes) * 60).to_be_bytes().to_vec();
        let read = |answer: &[u8]| Some(answer.get(..2)?.to_vec());
        let (question, order) = ((razer::GET_SLEEP, vec![]), (razer::SET_SLEEP, seconds.clone()));
        Self { question, order, read, value: seconds, moves: false }
    }

    fn low_battery(percent: u8) -> Self {
        let level = vec![razer::from_percent(percent)];
        let read = |answer: &[u8]| Some(answer.get(..1)?.to_vec());
        let (question, order) = ((razer::GET_LOW_BATTERY, vec![]), (razer::SET_LOW_BATTERY, level.clone()));
        Self { question, order, read, value: level, moves: false }
    }

    /// The first one says that the sensor does not follow what it learned about a surface.
    fn lift(sensor: u8, (kind, height): (u8, u8)) -> [Self; 2] {
        let surface = Self {
            question: (razer::GET_SURFACE, vec![0, sensor]),
            order: (razer::SET_SURFACE, vec![0, sensor, 0]),
            read: |answer| Some(answer.get(2..3)?.to_vec()),
            value: vec![0],
            moves: false,
        };
        let lift = Self {
            question: (razer::GET_LIFT, vec![0, sensor]),
            order: (razer::SET_LIFT, vec![0, sensor, kind, height]),
            read: |answer| Some(answer.get(2..4)?.to_vec()),
            value: vec![kind, height],
            moves: false,
        };
        [surface, lift]
    }
}

/// What the mouse should have in one of its memories. In the layer `turning` the wheel is there for the sensitivity.
fn wanted(model: &MouseModel, profile: &MouseProfile, memory: u8, active: bool, turning: Option<bool>) -> Vec<Setting> {
    let mut wanted = Vec::new();
    for (layer, hypershift) in [(0, false), (1, true)] {
        for (index, button) in model.buttons.iter().enumerate() {
            let function = match (button.usual, profile.action(model, button, hypershift).doer()) {
                (Usual::Click(Click::ScrollUp), _) if turning == Some(hypershift) => Function::media(host::TURN_UP),
                (Usual::Click(Click::ScrollDown), _) if turning == Some(hypershift) => Function::media(host::TURN_DOWN),
                (_, Doer::Mouse(function)) => function,
                (_, Doer::Computer) => Function::media(host::code(index, hypershift)),
            };
            wanted.push(Setting::button(memory, button.code, layer, function));
        }
    }
    let stages = Stages { active: profile.stage, dpi: profile.dpi.clone() };
    wanted.push(Setting::stages(memory, &stages, active));
    wanted
}

/// What the mouse has, as far as that is known.
type Known = HashMap<(Command, Vec<u8>), Vec<u8>>;

/// Sets what is not set yet, and returns how many messages that took.
fn apply(mouse: &impl Ask, wanted: &[Setting], known: &mut Known) -> std::result::Result<usize, Trouble> {
    let mut changes = 0;
    for setting in wanted {
        let current = match known.get(&setting.question) {
            Some(value) if !setting.moves => Some(value.clone()),
            _ => (setting.read)(&mouse.ask(setting.question.0, &setting.question.1)?),
        };
        if current.as_ref() != Some(&setting.value) {
            // If this fails, nobody knows what it has.
            known.remove(&setting.question);
            mouse.ask(setting.order.0, &setting.order.1)?;
            changes += 1;
        }
        known.insert(setting.question.clone(), setting.value.clone());
    }
    Ok(changes)
}

/// Reads what a mouse does now, for those who never used this program or Synapse before.
pub fn read(mouse: &impl Ask, model: &MouseModel) -> std::result::Result<settings::Mouse, Trouble> {
    let mut profile = MouseProfile::default();
    let polling = mouse.ask(razer::GET_POLLING, &[])?;
    profile.polling = 1000 / u16::from(polling[0].max(1));
    if let Some(stages) = Stages::read(&mouse.ask(razer::GET_STAGES, &[NOW])?) {
        (profile.dpi, profile.stage) = (stages.dpi, stages.active);
    }
    for (layer, buttons) in [(0, &mut profile.buttons), (1, &mut profile.hypershift)] {
        for button in model.buttons {
            let answer = mouse.ask(razer::GET_BUTTON, &[NOW, button.code, layer])?;
            let action = Function::read(&answer).and_then(Action::of);
            if let Some(action) = action.filter(|action| *action != button.usual()) {
                buttons.insert(button.id.into(), action);
            }
        }
    }
    profile.fit(model);
    let seconds = mouse.ask(razer::GET_SLEEP, &[])?;
    let sleep_after = (u16::from_be_bytes([seconds[0], seconds[1]]) / 60).clamp(1, 15) as u8;
    let low_battery = razer::percent(mouse.ask(razer::GET_LOW_BATTERY, &[])?[0]);
    Ok(settings::Mouse { sleep_after, low_battery, profiles: vec![profile], ..Default::default() })
}

/// What the thread is told.
pub enum Note {
    Common(Event),
    Told(razer::Event),
    /// All buttons that are held now and send a number to the PC.
    Pressed(Vec<u16>),
    /// One of the parts that it listens to is gone.
    Unplugged,
}

impl From<Event> for Note {
    fn from(event: Event) -> Self {
        Self::Common(event)
    }
}

/// How long nothing should change before the mouse is told. Sliders send a lot.
const CALM: Duration = Duration::from_millis(120);
/// How long the settings should stay the same before they go to the lasting memory, which wears out with each change.
const STORE: Duration = Duration::from_secs(20);
/// How often to ask for the battery. The mouse also tells by itself, but not each time.
const BATTERY: Duration = Duration::from_secs(600);
/// How many seconds to wait before trying again.
const RETRY: [u64; 5] = [1, 2, 5, 15, 60];

/// What is going on while somebody holds a button with which the wheel changes the sensitivity.
struct Turn {
    /// The layer that the button is in. The wheel counts in the same one.
    hypershift: bool,
    /// The step in use and its value, once the mouse told them.
    at: Option<(u8, u16)>,
    /// How far the wheel was turned since the mouse was told.
    by: i32,
}

/// Looks after one model of mouse.
pub struct Keeper {
    model: &'static MouseModel,
    notes: Receiver<Note>,
    /// For what the mouse says.
    own: Sender<Note>,
    host: Sender<host::Note>,
    board: Arc<Board>,
    settings: Arc<Settings>,
    trying: bool,
    program: String,
    known: Known,
    /// The steps of the sensitivity that were set last.
    stages: Option<(Vec<u16>, u8)>,
    pressed: Vec<u16>,
    turn: Option<Turn>,
    /// For what happens to the mouse, and for its media keys.
    listeners: [Option<Listener>; 2],
    /// When to do what.
    apply_at: Option<Instant>,
    store_at: Option<Instant>,
    battery_at: Option<Instant>,
    turn_at: Option<Instant>,
    failures: usize,
    /// What went wrong the last time.
    problem: String,
}

impl Keeper {
    pub fn new(
        model: &'static MouseModel,
        (own, notes): (Sender<Note>, Receiver<Note>),
        host: Sender<host::Note>,
        board: Arc<Board>,
        settings: Arc<Settings>,
    ) -> Self {
        let now = Some(Instant::now());
        Self {
            model,
            notes,
            own,
            host,
            board,
            settings,
            trying: false,
            program: String::new(),
            known: Known::new(),
            stages: None,
            pressed: Vec::new(),
            turn: None,
            listeners: [None, None],
            apply_at: now,
            store_at: now,
            battery_at: now,
            turn_at: None,
            failures: 0,
            problem: String::new(),
        }
    }

    pub fn run(mut self) {
        loop {
            let due = [self.apply_at, self.store_at, self.battery_at, self.turn_at].into_iter().flatten().min();
            let note = match due {
                Some(due) => match self.notes.recv_timeout(due.saturating_duration_since(Instant::now())) {
                    Ok(note) => note,
                    Err(RecvTimeoutError::Timeout) => {
                        self.work();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match self.notes.recv() {
                    Ok(note) => note,
                    Err(_) => return,
                },
            };
            if !self.react(note) {
                return;
            }
        }
    }

    /// Returns whether to go on.
    fn react(&mut self, note: Note) -> bool {
        let soon = Some(Instant::now() + CALM);
        match note {
            Note::Common(Event::Settings { settings, trying }) => {
                (self.settings, self.trying) = (settings, trying);
                (self.apply_at, self.failures) = (soon, 0);
                self.store_at = Some(Instant::now() + STORE);
            }
            Note::Common(Event::Program(program)) => {
                let before = self.profile().map(|profile| profile.name.clone());
                self.program = program;
                if self.profile().map(|profile| profile.name.clone()) != before {
                    self.apply_at = soon;
                }
            }
            Note::Common(Event::Devices) => {
                (self.apply_at, self.battery_at, self.failures) = (soon, soon, 0);
                // There was nothing to do for one that was not there.
                self.store_at.get_or_insert(Instant::now() + STORE);
            }
            Note::Common(Event::Wake) => self.start_over(),
            Note::Common(Event::Sleep(_)) => {}
            Note::Common(Event::Stop(done)) => {
                self.prepare_to_stop();
                if self.apply_at.is_some() || self.store_at.is_some() {
                    self.work();
                }
                drop(done);
                return false;
            }
            // It forgot everything in its first memory while it was off.
            Note::Told(razer::Event::Connected(true)) => self.start_over(),
            Note::Told(razer::Event::Connected(false)) => self.tell(|mouse| mouse.is_awake = false),
            Note::Told(razer::Event::Dpi(dpi)) => self.tell(|mouse| mouse.dpi = Some(dpi)),
            Note::Told(razer::Event::Battery { level, charging }) => self.tell_battery(level, charging),
            Note::Pressed(pressed) => self.compare(pressed),
            Note::Unplugged => self.apply_at = soon,
        }
        true
    }

    /// Has everything that is still to do done at once. Without this program there are no profiles for programs, so the
    /// chosen one counts again.
    fn prepare_to_stop(&mut self) {
        let name = |keeper: &Self| keeper.profile().map(|profile| profile.name.clone());
        let before = name(self);
        self.program.clear();
        let now = Some(Instant::now());
        self.apply_at = if self.apply_at.is_some() || name(self) != before { now } else { None };
        self.store_at = self.store_at.and(now).filter(|_| !self.trying);
        (self.battery_at, self.turn_at) = (None, None);
    }

    fn start_over(&mut self) {
        self.known.clear();
        let soon = Some(Instant::now() + CALM);
        (self.apply_at, self.battery_at, self.failures) = (soon, soon, 0);
    }

    /// Finds out whether the wheel is there for the sensitivity, and how far it was turned.
    fn compare(&mut self, pressed: Vec<u16>) {
        let is_new = |code| pressed.contains(&code) && !self.pressed.contains(&code);
        let by = i32::from(is_new(host::TURN_UP)) - i32::from(is_new(host::TURN_DOWN));
        let held = self.profile().and_then(|profile| {
            pressed.iter().filter_map(|code| button_of(self.model, *code)).find_map(|(button, hypershift)| {
                (profile.action(self.model, button, hypershift) == Action::Dpi(Dpi::Wheel)).then_some(hypershift)
            })
        });
        self.pressed = pressed;
        let now = Some(Instant::now());
        match (&mut self.turn, held) {
            (None, Some(hypershift)) => {
                self.turn = Some(Turn { hypershift, at: None, by: 0 });
                self.turn_at = now;
            }
            (Some(turn), Some(_)) if by != 0 => {
                turn.by += by;
                self.turn_at = now;
            }
            (Some(turn), None) => {
                if let Some((stage, dpi)) = turn.at {
                    _ = self.host.send(host::Note::Sensitivity { mouse: self.model, stage, dpi });
                }
                (self.turn, self.turn_at, self.apply_at) = (None, None, now);
            }
            _ => {}
        }
    }

    fn turn(&mut self, mouse: &impl Ask) -> std::result::Result<(), Trouble> {
        let Some(turn) = &self.turn else { return Ok(()) };
        let (stage, before) = match turn.at {
            Some(at) => at,
            None => {
                let stages = Stages::read(&mouse.ask(razer::GET_STAGES, &[NOW])?).ok_or(Trouble::NoAnswer)?;
                if let Some(profile) = self.profile().cloned() {
                    let wanted = wanted(self.model, &profile, NOW, false, Some(turn.hypershift));
                    apply(mouse, &wanted, &mut self.known)?;
                }
                let dpi = stages.dpi.get(usize::from(stages.active).saturating_sub(1));
                (stages.active.max(1), *dpi.ok_or(Trouble::NoAnswer)?)
            }
        };
        let Some(turn) = &mut self.turn else { return Ok(()) };
        let wish = i32::from(before) + turn.by * i32::from(self.model.dpi_step);
        let dpi = self.model.fit_dpi(wish.clamp(0, u16::MAX.into()) as u16);
        (turn.at, turn.by) = (Some((stage, dpi)), 0);
        if dpi != before {
            let [high, low] = dpi.to_be_bytes();
            mouse.ask(razer::SET_DPI, &[NOW, high, low, high, low, 0, 0])?;
            self.tell(|mouse| mouse.dpi = Some(dpi));
        }
        Ok(())
    }

    fn profile(&self) -> Option<&MouseProfile> {
        let mouse = self.settings.mice.get(self.model.id)?;
        mouse.profiles.get(current(&mouse.profiles, &mouse.profile, &self.program))
    }

    fn tell(&self, change: impl FnOnce(&mut status::Mouse)) {
        self.board.change(|status| change(status.mice.entry(self.model.id.into()).or_default()));
    }

    fn tell_battery(&self, level: u8, is_charging: bool) {
        let limit = self.settings.mice.get(self.model.id).map_or(0, |mouse| mouse.low_battery);
        self.tell(|mouse| {
            (mouse.battery, mouse.is_charging) = (Some(level), is_charging);
            // A little more than the limit does not end it, or it would come and go.
            let limit = if mouse.is_low { limit + 3 } else { limit };
            mouse.is_low = level <= limit && !is_charging;
        });
    }

    /// Does what is due.
    fn work(&mut self) {
        let is_due = |at: Option<Instant>| at.is_some_and(|at| at <= Instant::now());
        let Some(link) = Link::open(self.model) else {
            self.listeners = [None, None];
            self.known.clear();
            self.turn = None;
            (self.apply_at, self.store_at, self.battery_at, self.turn_at) = (None, None, None, None);
            self.board.change(|status| _ = status.mice.remove(self.model.id));
            return;
        };
        self.listen();
        let result = (|| {
            if is_due(self.turn_at) {
                self.turn(&link)?;
                self.turn_at = None;
            }
            if is_due(self.apply_at) {
                self.apply_now(&link)?;
                self.apply_at = None;
            }
            if is_due(self.store_at) {
                // What somebody only tries does not last.
                if !self.trying {
                    self.store(&link)?;
                }
                self.store_at = None;
            }
            if is_due(self.battery_at) {
                let answer = link.ask(razer::GET_BATTERY, &[])?;
                self.tell_battery(razer::percent(answer[1]), false);
                self.battery_at = Some(Instant::now() + BATTERY);
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                (self.failures, self.problem) = (0, String::new());
                self.tell(|mouse| (mouse.is_awake, mouse.problem) = (true, String::new()));
            }
            Err(trouble) => self.note_failure(trouble),
        }
    }

    fn note_failure(&mut self, trouble: Trouble) {
        let pause = Duration::from_secs(RETRY[self.failures.min(RETRY.len() - 1)]);
        self.failures += 1;
        let at = Some(Instant::now() + pause);
        for due in [&mut self.apply_at, &mut self.store_at, &mut self.battery_at, &mut self.turn_at] {
            if due.is_some_and(|due| due <= Instant::now()) {
                *due = at;
            }
        }
        self.known.clear();
        let problem = match trouble {
            Trouble::Asleep => String::new(),
            Trouble::Gone => "Lost the mouse".into(),
            Trouble::NoAnswer => "The mouse does not answer".into(),
            Trouble::Refused(status) => format!("The mouse did not take a setting (status {status})"),
        };
        if !problem.is_empty() && problem != self.problem {
            log(&format!("{}: {problem}", self.model.name));
        }
        self.problem.clone_from(&problem);
        self.tell(|mouse| (mouse.is_awake, mouse.problem) = (trouble != Trouble::Asleep, problem));
    }

    fn apply_now(&mut self, mouse: &impl Ask) -> std::result::Result<(), Trouble> {
        let Some(profile) = self.profile().cloned() else { return self.look(mouse) };
        let settings = &self.settings.mice[self.model.id];
        let stages = (profile.dpi.clone(), profile.stage);
        // The first time, the step that the mouse has is as good as any.
        let is_new = self.stages.as_ref().is_some_and(|last| *last != stages);
        let mut wanted = vec![Setting::normal_mode()];
        let turning = self.turn.as_ref().map(|turn| turn.hypershift);
        wanted.extend(self::wanted(self.model, &profile, NOW, is_new, turning));
        wanted.push(Setting::polling(profile.polling));
        if self.model.wireless {
            wanted.extend([Setting::sleep(settings.sleep_after), Setting::low_battery(settings.low_battery)]);
        }
        if let (Some(sensor), Some(code)) = (self.model.sensor, settings.lift.code()) {
            wanted.extend(Setting::lift(sensor, code));
        }
        let changes = apply(mouse, &wanted, &mut self.known)?;
        self.stages = Some(stages);
        if changes > 0 {
            log(&format!("{}: set {changes} things for the profile \"{}\"", self.model.name, profile.name));
        }
        self.tell(|mouse| mouse.profile = profile.name);
        self.look(mouse)
    }

    fn store(&mut self, mouse: &impl Ask) -> std::result::Result<(), Trouble> {
        let Some(settings) = self.settings.mice.get(self.model.id) else { return Ok(()) };
        let Some(profile) = settings.profiles.get(current(&settings.profiles, &settings.profile, "")) else {
            return Ok(());
        };
        let wanted = wanted(self.model, profile, STORED, true, None);
        let changes = apply(mouse, &wanted, &mut self.known)?;
        if changes > 0 {
            log(&format!("{}: stored {changes} things in the mouse", self.model.name));
        }
        Ok(())
    }

    /// Asks for what the window shows.
    fn look(&self, mouse: &impl Ask) -> std::result::Result<(), Trouble> {
        let firmware = mouse.ask(razer::GET_FIRMWARE, &[])?;
        let dpi = mouse.ask(razer::GET_DPI, &[NOW])?;
        self.tell(|mouse| {
            mouse.firmware = format!("{}.{}", firmware[0], firmware[1]);
            mouse.dpi = Some(u16::from_be_bytes([dpi[1], dpi[2]]));
        });
        Ok(())
    }

    /// Listens to the mouse, unless that is already so.
    fn listen(&mut self) {
        let is_missing = |listener: &Option<Listener>| !listener.as_ref().is_some_and(Listener::is_running);
        if is_missing(&self.listeners[0]) {
            let own = self.own.clone();
            let tell = move |_: &hid::Layout, report: Option<&[u8]>| {
                let note = report.map_or(Some(Note::Unplugged), |report| razer::Event::read(report).map(Note::Told));
                _ = note.map(|note| own.send(note));
            };
            self.listeners[0] = self.listen_to(self.model.events, tell);
        }
        if is_missing(&self.listeners[1]) {
            let (host, own, model) = (self.host.clone(), self.own.clone(), self.model);
            let tell = move |layout: &hid::Layout, report: Option<&[u8]>| {
                let pressed = report.map(|report| layout.pressed(report)).unwrap_or_default();
                _ = own.send(Note::Pressed(pressed.clone()));
                _ = host.send(host::Note::Buttons { mouse: model, pressed });
                if report.is_none() {
                    _ = own.send(Note::Unplugged);
                }
            };
            self.listeners[1] = self.listen_to(self.model.media_keys, tell);
        }
    }

    fn listen_to(
        &self,
        part: &str,
        tell: impl FnMut(&hid::Layout, Option<&[u8]>) + Send + 'static,
    ) -> Option<Listener> {
        let path = hid::find(RAZER, self.model.product, part).into_iter().next();
        let listener = path.ok_or_else(|| "It is not there".into()).and_then(|path| Listener::start(&path, tell));
        listener.inspect_err(|problem| log(&format!("{}: could not listen to it. {problem}", self.model.name))).ok()
    }
}

/// The number of a button's code, for the window that shows which button is pressed.
pub fn button_of(model: &'static MouseModel, code: u16) -> Option<(&'static Button, bool)> {
    static RANGE: LazyLock<std::ops::Range<u16>> = LazyLock::new(|| host::code(0, false)..host::code(0, true) + 0x20);
    if !RANGE.contains(&code) {
        return None;
    }
    let hypershift = code >= host::code(0, true);
    let index = code - host::code(0, hypershift);
    Some((model.buttons.get(usize::from(index))?, hypershift))
}

#[cfg(test)]
mod tests;
