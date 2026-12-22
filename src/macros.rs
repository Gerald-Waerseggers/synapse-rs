//! Macros: keys, clicks and pauses that are played with one button.

use std::fmt;
use std::str::FromStr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::action::{Click, Play};
use crate::input;
use crate::keys::Key;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Macro {
    pub name: String,
    pub steps: Vec<Step>,
}

/// The settings file has them as short texts, such as "press Ctrl" or "wait 50".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Step {
    Key(Key, Direction),
    Click(Click, Direction),
    /// In milliseconds.
    Wait(u32),
    Text(String),
    /// Moves the pointer to a place on the screens.
    Move(i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Down,
    Up,
}

/// The buttons of a mouse that can be held, and the directions of its wheel.
const CLICKS: &[(Click, &str)] = &[
    (Click::Left, "left"),
    (Click::Right, "right"),
    (Click::Wheel, "wheel"),
    (Click::Back, "back"),
    (Click::Forward, "forward"),
    (Click::ScrollUp, "up"),
    (Click::ScrollDown, "down"),
    (Click::ScrollLeft, "to-the-left"),
    (Click::ScrollRight, "to-the-right"),
];
/// How many of them are buttons.
const BUTTONS: usize = 5;

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let verb = |direction: &Direction| if *direction == Direction::Down { "press" } else { "release" };
        match self {
            Self::Key(key, direction) => write!(f, "{} {}", verb(direction), key.name()),
            Self::Click(click, direction) => {
                let index = CLICKS.iter().position(|(other, _)| other == click).unwrap_or(0);
                let name = CLICKS[index].1;
                if index < BUTTONS { write!(f, "{} mouse {name}", verb(direction)) } else { write!(f, "scroll {name}") }
            }
            Self::Wait(time) => write!(f, "wait {time}"),
            Self::Text(text) => write!(f, "type {text}"),
            Self::Move(x, y) => write!(f, "move {x} {y}"),
        }
    }
}

impl FromStr for Step {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let unknown = || format!("\"{text}\" is not a step of a macro");
        let (verb, rest) = text.split_once(' ').ok_or_else(unknown)?;
        let click = |name: &str, all: &[(Click, &str)]| {
            all.iter().find(|(_, other)| *other == name.trim()).map(|(click, _)| *click).ok_or_else(unknown)
        };
        Ok(match verb {
            "press" | "release" => {
                let direction = if verb == "press" { Direction::Down } else { Direction::Up };
                match rest.strip_prefix("mouse ") {
                    Some(button) => Self::Click(click(button, &CLICKS[..BUTTONS])?, direction),
                    None => Self::Key(rest.parse()?, direction),
                }
            }
            "scroll" => Self::Click(click(rest, &CLICKS[BUTTONS..])?, Direction::Down),
            "wait" => Self::Wait(rest.trim().parse().map_err(|_| unknown())?),
            "type" => Self::Text(rest.to_owned()),
            "move" => {
                let (x, y) = rest.trim().split_once(' ').ok_or_else(unknown)?;
                Self::Move(x.parse().map_err(|_| unknown())?, y.trim().parse().map_err(|_| unknown())?)
            }
            _ => return Err(unknown()),
        })
    }
}

impl TryFrom<String> for Step {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Step> for String {
    fn from(step: Step) -> Self {
        step.to_string()
    }
}

/// What plays the steps: the PC, or a test.
pub trait Performer: Send + 'static {
    fn perform(&mut self, step: &Step);
}

/// The PC itself.
pub struct Computer;

impl Performer for Computer {
    fn perform(&mut self, step: &Step) {
        match step {
            Step::Key(key, direction) => input::key(*key, *direction == Direction::Down),
            Step::Click(click, direction) => input::click(*click, *direction == Direction::Down),
            Step::Text(text) => input::text(text),
            Step::Move(x, y) => input::move_to(*x, *y),
            Step::Wait(_) => {}
        }
    }
}

/// A macro that is being played, from a thread of its own.
pub struct Playing {
    stop: Sender<()>,
    thread: JoinHandle<()>,
    pub play: Play,
}

/// The shortest time that an endless macro takes for one round, so that one without pauses does not flood the PC.
const SHORTEST: Duration = Duration::from_millis(10);

impl Playing {
    pub fn start(steps: Vec<Step>, play: Play, performer: impl Performer) -> Self {
        let rounds = match play {
            Play::Once | Play::Sequence => Some(1),
            Play::Times(times) => Some(times.max(1)),
            Play::WhileHeld | Play::Toggle => None,
        };
        let (stop, stopped) = mpsc::channel();
        let thread = thread::spawn(move || play_rounds(&steps, rounds, &stopped, performer));
        Self { stop, thread, play }
    }

    pub fn is_over(&self) -> bool {
        self.thread.is_finished()
    }

    /// Stops it, and waits until all keys are up again.
    pub fn stop(self) {
        _ = self.stop.send(());
        _ = self.thread.join();
    }
}

fn play_rounds(steps: &[Step], rounds: Option<u16>, stopped: &Receiver<()>, mut performer: impl Performer) {
    let has_pause = steps.iter().any(|step| matches!(step, Step::Wait(time) if *time > 0));
    // What is down now, so that nothing stays down.
    let mut held: Vec<Step> = Vec::new();
    let mut round = 0;
    'all: while rounds.is_none_or(|rounds| round < rounds) {
        for step in steps {
            let is_stopped = match step {
                Step::Wait(time) => is_told(stopped, Duration::from_millis((*time).into())),
                _ => !matches!(stopped.try_recv(), Err(TryRecvError::Empty)),
            };
            if is_stopped {
                break 'all;
            }
            performer.perform(step);
            match step {
                Step::Key(_, Direction::Down) => held.push(step.clone()),
                Step::Click(click, Direction::Down) if CLICKS[..BUTTONS].iter().any(|(one, _)| one == click) => {
                    held.push(step.clone());
                }
                Step::Key(key, Direction::Up) => held.retain(|other| *other != Step::Key(*key, Direction::Down)),
                Step::Click(click, Direction::Up) => {
                    held.retain(|other| *other != Step::Click(*click, Direction::Down));
                }
                _ => {}
            }
        }
        round = round.saturating_add(1);
        if rounds.is_none() && !has_pause && is_told(stopped, SHORTEST) {
            break;
        }
    }
    for step in held.iter().rev() {
        performer.perform(&match step {
            Step::Key(key, _) => Step::Key(*key, Direction::Up),
            Step::Click(click, _) => Step::Click(*click, Direction::Up),
            _ => continue,
        });
    }
}

/// Waits, unless it is told to stop.
fn is_told(stopped: &Receiver<()>, time: Duration) -> bool {
    stopped.recv_timeout(time) != Err(RecvTimeoutError::Timeout)
}

/// The parts of a macro that [`Play::Sequence`] plays one after the other: each ends when no key is down any more.
pub fn parts(steps: &[Step]) -> Vec<Vec<Step>> {
    let mut parts = Vec::new();
    let (mut part, mut down) = (Vec::new(), 0);
    for step in steps {
        match step {
            // A pause between two parts belongs to neither.
            Step::Wait(_) if down == 0 => continue,
            Step::Key(_, Direction::Down) => down += 1,
            Step::Key(_, Direction::Up) | Step::Click(_, Direction::Up) => down -= 1,
            Step::Click(click, Direction::Down) if CLICKS[..BUTTONS].iter().any(|(one, _)| one == click) => down += 1,
            _ => {}
        }
        part.push(step.clone());
        if down <= 0 {
            parts.push(std::mem::take(&mut part));
            down = 0;
        }
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}
