//! What this window finds out by itself: what is plugged in, and how loud the headset is. A thread does that, because
//! some of it takes a moment.
//!
//! Windows keeps how loud things are, so it is not in the settings. What is changed here counts at once.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use synapse_rs::audio::{self, Endpoint, Found, Kind, Volume};
use synapse_rs::devices::{HEADSETS, MICE};
use synapse_rs::hear::{Hearing, Voice};
use synapse_rs::mouse::{self, Link};
use synapse_rs::settings::Parts;
use synapse_rs::{combo, effects, settings, synapse, thx};

/// An output of a headset, or its microphone.
#[derive(Clone, PartialEq)]
pub struct Part {
    /// The headset's name in the settings.
    pub headset: String,
    pub endpoint: Endpoint,
    pub level: f32,
    pub is_muted: bool,
}

#[derive(Clone, Default, PartialEq)]
pub struct Seen {
    /// What is plugged in, by the names in the settings.
    pub connected: Vec<String>,
    /// What mice are set to that have no settings yet.
    pub found: BTreeMap<&'static str, settings::Mouse>,
    pub parts: Vec<Part>,
    /// The outputs and microphones that do not belong to a headset that the program knows.
    pub others: Vec<Found>,
    /// How the effects are for those that somebody put together, by what Windows calls them.
    pub effects: BTreeMap<String, effects::State>,
    pub has_effects: bool,
    /// Whether an administrator is asked at the moment, or at work.
    pub is_installing: bool,
    /// Why the effects could not be installed or removed.
    pub effects_problem: String,
    /// The surround modes that are installed: the name of each, and what people call it.
    pub modes: Arc<BTreeMap<String, String>>,
    pub is_synapse_running: bool,
    /// The microphone that is played in the headphones.
    pub heard: Option<String>,
    /// Why the microphone cannot be heard.
    pub problem: String,
}

impl Seen {
    pub fn is_connected(&self, id: &str) -> bool {
        self.connected.iter().any(|other| other == id)
    }

    /// The parts of one headset.
    pub fn part(&self, headset: &str, kind: Kind) -> Option<&Part> {
        self.parts.iter().find(|part| part.headset == headset && part.endpoint.kind == kind)
    }
}

enum Order {
    Level(String, f32),
    Mute(String, bool),
    /// Plays a microphone in the headphones, or ends that.
    Hear(Option<String>),
    /// Finds out what a mouse is set to.
    Read(&'static str),
    /// Which outputs and microphones somebody put together.
    Combos(Combos),
    /// Installs the effects for these outputs and microphones, or removes all of them.
    Install(Vec<String>),
    RemoveEffects,
}

/// By their names in the settings.
pub type Combos = BTreeMap<String, Parts>;

pub struct Watcher {
    seen: Arc<Mutex<Seen>>,
    orders: Sender<Order>,
}

const LOOK: Duration = Duration::from_millis(500);
/// How often to look for devices, which takes longer.
const SEARCH: Duration = Duration::from_secs(2);

impl Watcher {
    pub fn start(window: egui::Context) -> Self {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (orders, inbox) = mpsc::channel();
        let shared = seen.clone();
        thread::spawn(move || watch(&window, &inbox, &shared));
        Self { seen, orders }
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().map(|seen| seen.clone()).unwrap_or_default()
    }

    pub fn read_mouse(&self, model: &'static str) {
        _ = self.orders.send(Order::Read(model));
    }

    pub fn follow_combos(&self, combos: Combos) {
        _ = self.orders.send(Order::Combos(combos));
    }

    /// Has the effects installed for some outputs and microphones. Windows asks an administrator first.
    pub fn install_effects(&self, ids: Vec<String>) {
        self.expect_installation(Order::Install(ids));
    }

    pub fn remove_effects(&self) {
        self.expect_installation(Order::RemoveEffects);
    }

    fn expect_installation(&self, order: Order) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.is_installing = true;
        }
        _ = self.orders.send(order);
    }

    pub fn set_level(&self, part: &Part, level: f32) {
        self.change(part, |part| part.level = level);
        _ = self.orders.send(Order::Level(part.endpoint.id.clone(), level));
    }

    pub fn mute(&self, part: &Part, on: bool) {
        self.change(part, |part| part.is_muted = on);
        _ = self.orders.send(Order::Mute(part.endpoint.id.clone(), on));
    }

    /// So that a slider does not jump back until Windows has it.
    fn change(&self, part: &Part, change: impl FnOnce(&mut Part)) {
        if let Ok(mut seen) = self.seen.lock()
            && let Some(own) = seen.parts.iter_mut().find(|own| own.endpoint.id == part.endpoint.id)
        {
            change(own);
        }
    }

    /// Plays a microphone in the headphones, or ends that.
    pub fn hear(&self, part: Option<&Part>) {
        let id = part.map(|part| part.endpoint.id.clone());
        if let Ok(mut seen) = self.seen.lock() {
            seen.heard.clone_from(&id);
        }
        _ = self.orders.send(Order::Hear(id));
    }
}

fn watch(window: &egui::Context, inbox: &Receiver<Order>, shared: &Mutex<Seen>) {
    let mut parts: Vec<(String, Endpoint)> = Vec::new();
    let mut searched: Option<Instant> = None;
    let mut hearing: Option<Hearing> = None;
    let mut combos = Combos::new();
    loop {
        let before = shared.lock().map(|seen| seen.clone()).unwrap_or_default();
        let mut now = before.clone();
        if searched.is_none_or(|searched| searched.elapsed() >= SEARCH) {
            parts = search(&mut now, &combos);
            searched = Some(Instant::now());
        }
        now.parts = parts.iter().filter_map(|(headset, endpoint)| look(headset, endpoint).ok()).collect();
        if let Some(hearing) = hearing.take_if(|hearing| hearing.is_over()) {
            (now.heard, now.problem) = (None, hearing.end().err().unwrap_or_default());
        }
        if now != before
            && let Ok(mut seen) = shared.lock()
        {
            *seen = now;
            window.request_repaint();
        }

        let first = match inbox.recv_timeout(LOOK) {
            Ok(order) => Some(order),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        for order in first.into_iter().chain(inbox.try_iter()) {
            match order {
                Order::Combos(new) => (combos, searched) = (new, None),
                Order::Install(ids) => (_, searched) = (finish(effects::ask_to_install(&ids), shared), None),
                Order::RemoveEffects => (_, searched) = (finish(effects::ask_to_remove(), shared), None),
                order => follow(order, &mut hearing, shared),
            }
        }
    }
}

/// Writes down how it went to install or remove the effects.
fn finish(result: synapse_rs::Result<()>, shared: &Mutex<Seen>) {
    if let Ok(mut seen) = shared.lock() {
        (seen.is_installing, seen.effects_problem) = (false, result.err().unwrap_or_default());
    }
}

/// How loud a part is now.
///
/// This asks Windows for the volume each time. One that is kept stops working without a word when the sound of Windows
/// restarts, as it does when the effects are installed.
fn look(headset: &str, endpoint: &Endpoint) -> windows::core::Result<Part> {
    let volume = Volume::of(&endpoint.id)?;
    let (level, is_muted) = (volume.level()?, volume.is_muted()?);
    Ok(Part { headset: headset.to_owned(), endpoint: endpoint.clone(), level, is_muted })
}

/// Looks for devices, and returns the outputs and microphones of the headsets with the names of these.
fn search(seen: &mut Seen, combos: &Combos) -> Vec<(String, Endpoint)> {
    seen.others = audio::others();
    let models = HEADSETS.iter().filter(|model| model.is_connected()).map(|model| (model.id, audio::endpoints(model)));
    let combos = combos.iter().map(|(id, parts)| (id.as_str(), combo::endpoints(parts, &seen.others)));
    let combos: Vec<_> = combos.filter(|(_, endpoints)| !endpoints.is_empty()).collect();
    let parts = combos.iter().flat_map(|(_, endpoints)| endpoints);
    seen.effects = parts.map(|endpoint| (endpoint.id.clone(), effects::state(&endpoint.id))).collect();
    seen.has_effects = effects::is_installed();

    let headsets: Vec<_> = models.chain(combos).collect();
    let mice = MICE.iter().filter(|model| model.is_connected()).map(|model| model.id);
    seen.connected = mice.chain(headsets.iter().map(|(id, _)| *id)).map(str::to_owned).collect();
    seen.is_synapse_running = synapse::is_running();

    let parts =
        headsets.into_iter().flat_map(|(id, endpoints)| endpoints.into_iter().map(|part| (id.to_owned(), part)));
    let parts: Vec<_> = parts.collect();
    let settings = parts.iter().find_map(|(_, endpoint)| endpoint.settings.as_deref());
    if let Some(settings) = settings
        && seen.modes.is_empty()
    {
        seen.modes = Arc::new(thx::modes(Path::new(settings)));
    }
    parts
}

fn follow(order: Order, hearing: &mut Option<Hearing>, shared: &Mutex<Seen>) {
    match order {
        // When it does not work, the slider goes back by itself.
        Order::Level(id, level) => _ = Volume::of(&id).and_then(|volume| volume.set_level(level)),
        Order::Mute(id, on) => _ = Volume::of(&id).and_then(|volume| volume.mute(on)),
        Order::Hear(id) => {
            // Two at once would be hard to understand.
            *hearing = None;
            let mut problem = String::new();
            if let Some(id) = &id {
                let parts = shared.lock().map(|seen| seen.parts.clone()).unwrap_or_default();
                match hear(id, &parts) {
                    Ok(new) => *hearing = Some(new),
                    Err(text) => problem = text,
                }
            }
            if let Ok(mut seen) = shared.lock() {
                (seen.heard, seen.problem) = (id.filter(|_| hearing.is_some()), problem);
            }
        }
        Order::Combos(_) | Order::Install(_) | Order::RemoveEffects => {}
        Order::Read(id) => {
            let Some(model) = MICE.iter().find(|model| model.id == id) else { return };
            // It may be asleep. Then somebody asks again.
            if let Some(Ok(settings)) = Link::open(model).map(|link| mouse::read(&link, model))
                && let Ok(mut seen) = shared.lock()
            {
                seen.found.insert(id, settings);
            }
        }
    }
}

/// Plays a microphone in the headphones of the same headset.
fn hear(microphone: &str, parts: &[Part]) -> synapse_rs::Result<Hearing> {
    let find = |is_it: &dyn Fn(&Part) -> bool| parts.iter().find(|part| is_it(part));
    let headset = &find(&|part| part.endpoint.id == microphone).ok_or("The microphone is not there any more")?.headset;
    let output = [Kind::Game, Kind::Chat]
        .iter()
        .find_map(|kind| find(&|part| part.headset == *headset && part.endpoint.kind == *kind))
        .ok_or("Windows has no output for this headset")?;
    Hearing::start(microphone, &output.endpoint.id, Voice::WithEffects, 1.0)
}
