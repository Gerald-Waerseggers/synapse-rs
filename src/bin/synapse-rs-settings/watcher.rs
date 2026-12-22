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
use synapse_rs::audio::{self, Endpoint, Kind, Volume};
use synapse_rs::devices::{HEADSETS, MICE};
use synapse_rs::hear::Hearing;
use synapse_rs::mouse::{self, Link};
use synapse_rs::{settings, synapse, thx};

/// An output of a headset, or its microphone.
#[derive(Clone, PartialEq)]
pub struct Part {
    /// The headset's name in the settings.
    pub model: &'static str,
    pub endpoint: Endpoint,
    pub level: f32,
    pub is_muted: bool,
}

#[derive(Clone, Default, PartialEq)]
pub struct Seen {
    /// What is plugged in, by the names in the settings.
    pub connected: Vec<&'static str>,
    /// What mice are set to that have no settings yet.
    pub found: BTreeMap<&'static str, settings::Mouse>,
    pub parts: Vec<Part>,
    /// The surround modes that are installed: the name of each, and what people call it.
    pub modes: Arc<BTreeMap<String, String>>,
    pub is_synapse_running: bool,
    /// The microphone that is played in the headphones.
    pub heard: Option<String>,
    /// Why the microphone cannot be heard.
    pub problem: String,
}

enum Order {
    Level(String, f32),
    Mute(String, bool),
    /// Plays a microphone in the headphones, or ends that.
    Hear(Option<String>),
    /// Finds out what a mouse is set to.
    Read(&'static str),
}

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
    let mut volumes: Vec<(Part, Volume)> = Vec::new();
    let mut searched: Option<Instant> = None;
    let mut hearing: Option<Hearing> = None;
    loop {
        let before = shared.lock().map(|seen| seen.clone()).unwrap_or_default();
        let mut now = before.clone();
        if searched.is_none_or(|searched| searched.elapsed() >= SEARCH) {
            search(&mut now, &mut volumes);
            searched = Some(Instant::now());
        }
        for (part, volume) in &mut volumes {
            if let (Ok(level), Ok(is_muted)) = (volume.level(), volume.is_muted()) {
                (part.level, part.is_muted) = (level, is_muted);
            }
        }
        now.parts = volumes.iter().map(|(part, _)| part.clone()).collect();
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
            follow(order, &volumes, &mut hearing, shared);
        }
    }
}

fn search(seen: &mut Seen, volumes: &mut Vec<(Part, Volume)>) {
    let mice = MICE.iter().filter(|model| model.is_connected()).map(|model| model.id);
    let headsets = HEADSETS.iter().filter(|model| model.is_connected()).map(|model| model.id);
    seen.connected = mice.chain(headsets).collect();
    seen.is_synapse_running = synapse::is_running();

    let mut found = Vec::new();
    for model in HEADSETS.iter().filter(|model| seen.connected.contains(&model.id)) {
        for endpoint in audio::endpoints(model) {
            found.push(match volumes.iter().position(|(part, _)| part.endpoint == endpoint) {
                Some(index) => volumes.swap_remove(index),
                None => {
                    let Ok(volume) = Volume::of(&endpoint) else { continue };
                    (Part { model: model.id, endpoint, level: 0.0, is_muted: false }, volume)
                }
            });
        }
    }
    *volumes = found;
    let settings = volumes.iter().find_map(|(part, _)| part.endpoint.settings.as_deref());
    if let Some(settings) = settings
        && seen.modes.is_empty()
    {
        seen.modes = Arc::new(thx::modes(Path::new(settings)));
    }
}

fn follow(order: Order, volumes: &[(Part, Volume)], hearing: &mut Option<Hearing>, shared: &Mutex<Seen>) {
    let volume = |id: &str| volumes.iter().find(|(part, _)| part.endpoint.id == id).map(|(_, volume)| volume);
    match order {
        // When it does not work, the slider goes back by itself.
        Order::Level(id, level) => _ = volume(&id).map(|volume| volume.set_level(level)),
        Order::Mute(id, on) => _ = volume(&id).map(|volume| volume.mute(on)),
        Order::Hear(id) => {
            // Two at once would be hard to understand.
            *hearing = None;
            let mut problem = String::new();
            if let Some(id) = &id {
                match hear(id, volumes) {
                    Ok(new) => *hearing = Some(new),
                    Err(text) => problem = text,
                }
            }
            if let Ok(mut seen) = shared.lock() {
                (seen.heard, seen.problem) = (id.filter(|_| hearing.is_some()), problem);
            }
        }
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
fn hear(microphone: &str, volumes: &[(Part, Volume)]) -> synapse_rs::Result<Hearing> {
    let find = |is_it: &dyn Fn(&Part) -> bool| volumes.iter().map(|(part, _)| part).find(|part| is_it(part));
    let model = find(&|part| part.endpoint.id == microphone).ok_or("The microphone is not there any more")?.model;
    let output = [Kind::Game, Kind::Chat]
        .iter()
        .find_map(|kind| find(&|part| part.model == model && part.endpoint.kind == *kind))
        .ok_or("Windows has no output for this headset")?;
    Hearing::start(microphone, &output.endpoint.id)
}

/// The parts of one headset.
pub fn part_of<'a>(seen: &'a Seen, model: &str, kind: Kind) -> Option<&'a Part> {
    seen.parts.iter().find(|part| part.model == model && part.endpoint.kind == kind)
}
