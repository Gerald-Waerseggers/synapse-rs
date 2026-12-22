use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use synapse_rs::action::Play;
use synapse_rs::macros::{Performer, Playing, Step, parts};

/// Writes down what a macro does.
#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<String>>>);

impl Performer for Notes {
    fn perform(&mut self, step: &Step) {
        self.0.lock().unwrap().push(step.to_string());
    }
}

impl Notes {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }

    /// Waits until there are as many.
    fn wait_for(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.0.lock().unwrap().len() < count {
            assert!(Instant::now() < deadline, "only {:?}", self.take());
            thread::sleep(Duration::from_millis(1));
        }
    }
}

fn steps(steps: &[&str]) -> Vec<Step> {
    steps.iter().map(|step| step.parse().unwrap()).collect()
}

fn finish(playing: Playing) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !playing.is_over() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn steps_are_written_as_they_are_read() {
    let texts = [
        "press Ctrl",
        "release NumEnter",
        "press mouse left",
        "release mouse back",
        "scroll up",
        "scroll to-the-left",
        "wait 1500",
        "type Hello, world: 1 + 1 = 2",
        "move -1920 40",
    ];
    for text in texts {
        assert_eq!(text.parse::<Step>().unwrap().to_string(), text);
    }
    for text in ["press", "press Banana", "press mouse up", "scroll left", "wait long", "move 5", "jump 3", ""] {
        assert!(text.parse::<Step>().is_err(), "{text}");
    }
}

#[test]
fn a_macro_is_played_as_often_as_it_should() {
    let notes = Notes::default();
    let tap = steps(&["press A", "wait 1", "release A"]);
    finish(Playing::start(tap.clone(), Play::Once, notes.clone()));
    assert_eq!(notes.take(), ["press A", "wait 1", "release A"]);
    finish(Playing::start(tap, Play::Times(3), notes.clone()));
    assert_eq!(notes.take().len(), 9);
}

#[test]
fn nothing_stays_pressed_when_it_is_stopped() {
    let notes = Notes::default();
    let long = steps(&["press Ctrl", "press mouse left", "press A", "release A", "wait 60000", "type never"]);
    let playing = Playing::start(long, Play::WhileHeld, notes.clone());
    notes.wait_for(4);
    let start = Instant::now();
    playing.stop();
    assert!(start.elapsed() < Duration::from_secs(5));
    let notes = notes.take();
    assert_eq!(notes[..4], ["press Ctrl", "press mouse left", "press A", "release A"]);
    assert_eq!(notes[4..], ["release mouse left", "release Ctrl"]);
}

#[test]
fn an_endless_macro_without_pauses_leaves_time_for_others() {
    let notes = Notes::default();
    let playing = Playing::start(steps(&["press A", "release A"]), Play::Toggle, notes.clone());
    thread::sleep(Duration::from_millis(300));
    playing.stop();
    // One round takes at least 10 ms.
    let count = notes.take().len();
    assert!((4..=62).contains(&count), "{count}");
}

#[test]
fn a_sequence_goes_from_key_to_key() {
    let all = steps(&[
        "press Ctrl",
        "press C",
        "release C",
        "release Ctrl",
        "wait 50",
        "press A",
        "wait 20",
        "release A",
        "type Hi",
        "press B",
    ]);
    let parts: Vec<Vec<String>> = parts(&all).iter().map(|part| part.iter().map(Step::to_string).collect()).collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0], ["press Ctrl", "press C", "release C", "release Ctrl"]);
    assert_eq!(parts[1], ["press A", "wait 20", "release A"]);
    assert_eq!(parts[2], ["type Hi"]);
    assert_eq!(parts[3], ["press B"]);
    assert!(synapse_rs::macros::parts(&steps(&["wait 5"])).is_empty());
}
