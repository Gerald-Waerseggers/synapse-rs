//! What the parts of the running program are told. Each of them works on its own thread.

use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::settings::Settings;

#[derive(Clone, Debug)]
pub enum Event {
    /// The settings that count now. While somebody tries them in the settings window, they may change at any time.
    Settings {
        settings: Arc<Settings>,
        trying: bool,
    },
    /// Another program is in use. This is the name of its file, such as `game.exe`.
    Program(String),
    /// Something was plugged in or unplugged.
    Devices,
    /// The PC goes to sleep. It waits until everybody has let go of this.
    Sleep(Sender<()>),
    Wake,
    Stop(Sender<()>),
}

/// Everybody who is told.
#[derive(Default)]
pub struct Crew(Vec<Box<dyn Fn(Event) + Send + Sync>>);

impl Crew {
    pub fn add<T: From<Event> + Send + 'static>(&mut self, member: Sender<T>) {
        // One that is gone needs to know nothing.
        self.0.push(Box::new(move |event| _ = member.send(event.into())));
    }

    pub fn tell(&self, event: &Event) {
        self.0.iter().for_each(|tell| tell(event.clone()));
    }

    /// Tells everybody about something, and waits until they have dealt with it.
    pub fn announce(&self, event: fn(Sender<()>) -> Event, patience: Duration) {
        let (done, wait) = mpsc::channel();
        self.tell(&event(done));
        let deadline = Instant::now() + patience;
        while wait.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            != Err(RecvTimeoutError::Disconnected)
            && Instant::now() < deadline
        {}
    }
}
