//! The messages of the mouse, byte for byte.

use synapse_rs::razer::{
    self, Answer, Command, Event, Function, GET_BATTERY, GET_BUTTON, GET_STAGES, Report, SET_BUTTON, SET_POLLING,
    Stages,
};

fn message(command: Command, content: &[u8]) -> Report {
    razer::message(0x1f, command, content)
}

/// An answer to a message: the same with a status, other content, and the right sum.
fn answer(question: Report, status: u8, content: &[u8]) -> Report {
    let mut answer = question;
    answer[0] = status;
    answer[8..88].fill(0);
    answer[8..8 + content.len()].copy_from_slice(content);
    answer[88] = answer[2..88].iter().fold(0, |sum, byte| sum ^ byte);
    answer
}

#[test]
fn a_message_has_its_parts_in_place() {
    let report = message(SET_POLLING, &[1]);
    let mut expected = [0; 90];
    (expected[1], expected[5], expected[6], expected[7], expected[8]) = (0x1f, 1, 0, 5, 1);
    expected[88] = 1 ^ 5 ^ 1;
    assert_eq!(report, expected);

    let turbo = Function::turbo_click(1, 20);
    let report = message(SET_BUTTON, &turbo.content(1, 2, 1));
    assert_eq!(report[..18], [0, 0x1f, 0, 0, 0, 10, 2, 0x0c, 1, 2, 1, 14, 3, 1, 0, 50, 0, 0]);
    assert_eq!(report[88], 10 ^ 2 ^ 0x0c ^ 1 ^ 2 ^ 1 ^ 14 ^ 3 ^ 1 ^ 50);
    assert_eq!(report[89], 0);
}

#[test]
fn answers_are_told_apart() {
    let question = message(GET_BATTERY, &[]);
    // Right after it was sent, the question itself is still there.
    assert_eq!(Answer::read(&question, &question), Answer::Busy);
    assert_eq!(Answer::read(&answer(question, 1, &[]), &question), Answer::Busy);
    let Answer::Done(content) = Answer::read(&answer(question, 2, &[0, 143]), &question) else { panic!() };
    assert_eq!((content.len(), content[1]), (80, 143));
    assert_eq!(Answer::read(&answer(question, 4, &[]), &question), Answer::Asleep);
    assert_eq!(Answer::read(&answer(question, 5, &[]), &question), Answer::Refused(5));

    // Synapse has other numbers, and asks for other things.
    let mut foreign = answer(question, 2, &[0, 143]);
    foreign[1] = 0x1e;
    assert_eq!(Answer::read(&foreign, &question), Answer::Foreign);
    assert_eq!(Answer::read(&answer(question, 2, &[]), &message(GET_BUTTON, &[])), Answer::Foreign);
    let mut broken = answer(question, 2, &[0, 143]);
    broken[9] ^= 1;
    assert_eq!(Answer::read(&broken, &question), Answer::Foreign);
}

#[test]
fn stages_are_read_as_they_are_written() {
    let stages = Stages { active: 2, dpi: vec![500, 700, 900] };
    let (command, content) = stages.message(0);
    assert_eq!((command.size, command.class, command.id), (24, 4, 6));
    assert_eq!(content[..10], [0, 2, 3, 1, 1, 244, 1, 244, 0, 0]);
    let question = message(GET_STAGES, &[0]);
    let Answer::Done(content) = Answer::read(&answer(question, 2, &content), &question) else { panic!() };
    assert_eq!(Stages::read(&content), Some(stages));
    // One that claims to have more than fits is broken.
    assert_eq!(Stages::read(&[0, 1, 12, 1, 1, 244, 1, 244, 0, 0]), None);
}

#[test]
fn the_mouse_tells_what_happens() {
    let report = |bytes: &[u8]| {
        let mut report = [0; 16];
        report[..bytes.len()].copy_from_slice(bytes);
        Event::read(&report)
    };
    assert_eq!(report(&[5, 2, 2, 188, 2, 188]), Some(Event::Dpi(700)));
    assert_eq!(report(&[5, 9, 2]), Some(Event::Connected(false)));
    assert_eq!(report(&[5, 9, 3]), Some(Event::Connected(true)));
    assert_eq!(report(&[5, 49, 143, 0]), Some(Event::Battery { level: 56, charging: false }));
    assert_eq!(report(&[5, 9, 7]), None);
    assert_eq!(report(&[5, 77]), None);
    // This is the number of the reports with Razer's own keys.
    assert_eq!(report(&[4, 2, 2, 188]), None);
}

#[test]
fn battery_levels_keep_their_value() {
    assert_eq!((razer::percent(0), razer::percent(143), razer::percent(255)), (0, 56, 100));
    // Synapse sends 0D for its 5 %.
    assert_eq!(razer::from_percent(5), 0x0d);
    for percent in 0..=100 {
        assert_eq!(razer::percent(razer::from_percent(percent)), percent);
    }
}
