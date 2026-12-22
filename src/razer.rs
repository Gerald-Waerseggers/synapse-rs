//! The messages of Razer's mice. They are 90 bytes long, and the answer has the same form.
//!
//! `docs/SYNAPSE.md` has all of them in a table. Numbers of two bytes have the high one first.

pub const SIZE: usize = 90;
/// What a message can carry.
const CONTENT: usize = 80;

pub type Report = [u8; SIZE];

/// What a message is about, and how long its content is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Command {
    pub size: u8,
    pub class: u8,
    pub id: u8,
}

const fn command(size: u8, class: u8, id: u8) -> Command {
    Command { size, class, id }
}

// Synapse also has commands that write a serial number (22, 0, 02) and a colour of the case (3, 0, 06), reset the mouse
// (1, 0, 0B) and change what it is paired with (3, 0, 41 and 2, 0, 42). They are left out on purpose.

pub const GET_FIRMWARE: Command = command(2, 0x00, 0x81);
pub const GET_MODE: Command = command(2, 0x00, 0x84);
pub const SET_MODE: Command = command(2, 0x00, 0x04);
pub const GET_POLLING: Command = command(1, 0x00, 0x85);
pub const SET_POLLING: Command = command(1, 0x00, 0x05);
/// The answer has their number, and then the code of each.
pub const GET_BUTTONS: Command = command(80, 0x02, 0x84);
/// Its content is as long as the function that it sets.
pub const GET_BUTTON: Command = command(10, 0x02, 0x8c);
pub const SET_BUTTON: Command = command(10, 0x02, 0x0c);
pub const GET_DPI: Command = command(7, 0x04, 0x85);
pub const SET_DPI: Command = command(7, 0x04, 0x05);
pub const GET_STAGES: Command = command(80, 0x04, 0x86);
/// Its real size depends on the number of stages.
pub const SET_STAGES: Command = command(0, 0x04, 0x06);
pub const GET_BATTERY: Command = command(2, 0x07, 0x80);
pub const GET_LOW_BATTERY: Command = command(1, 0x07, 0x81);
pub const SET_LOW_BATTERY: Command = command(1, 0x07, 0x01);
pub const GET_SLEEP: Command = command(2, 0x07, 0x83);
pub const SET_SLEEP: Command = command(2, 0x07, 0x03);
pub const GET_SURFACE: Command = command(3, 0x0b, 0x83);
pub const SET_SURFACE: Command = command(3, 0x0b, 0x03);
pub const GET_LIFT: Command = command(4, 0x0b, 0x8b);
pub const SET_LIFT: Command = command(4, 0x0b, 0x0b);

/// Puts a message together. The first number is the one that the mouse wants its messages to have.
pub fn message(transaction: u8, command: Command, content: &[u8]) -> Report {
    let mut report = [0; SIZE];
    report[1] = transaction;
    (report[5], report[6], report[7]) = (command.size, command.class, command.id);
    let length = content.len().min(CONTENT);
    report[8..8 + length].copy_from_slice(&content[..length]);
    report[88] = checksum(&report);
    report
}

fn checksum(report: &Report) -> u8 {
    report[2..88].iter().fold(0, |sum, byte| sum ^ byte)
}

/// What came back after a message was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Done(Vec<u8>),
    /// It is still at work, so ask again.
    Busy,
    /// This belongs to another message, such as one of Synapse.
    Foreign,
    /// The receiver could not reach the mouse, which is asleep or switched off.
    Asleep,
    Refused(u8),
}

impl Answer {
    /// Reads what is there after a question was sent.
    pub fn read(report: &Report, question: &Report) -> Self {
        let what = |report: &Report| (report[1], report[6], report[7]);
        if what(report) != what(question) {
            return Self::Foreign;
        }
        match report[0] {
            0 | 1 => Self::Busy,
            2 if report[88] != checksum(report) => Self::Foreign,
            2 => Self::Done(report[8..8 + CONTENT].to_vec()),
            4 => Self::Asleep,
            status => Self::Refused(status),
        }
    }
}

/// What the mouse does by itself when a button is pressed: the kind, and up to five bytes that say more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub kind: u8,
    pub size: u8,
    pub data: [u8; 5],
}

impl Function {
    pub const OFF: Self = Self::new(0, &[]);

    pub const fn new(kind: u8, content: &[u8]) -> Self {
        let mut data = [0; 5];
        let mut index = 0;
        while index < content.len() {
            data[index] = content[index];
            index += 1;
        }
        Self { kind, size: content.len() as u8, data }
    }

    pub fn click(button: u8) -> Self {
        Self::new(1, &[button])
    }

    /// Keys of a keyboard. Each bit of the first number is one of the eight keys such as Ctrl.
    pub fn keys(modifiers: u8, key: u8) -> Self {
        Self::new(2, &[modifiers, key])
    }

    /// A key such as those for the volume.
    pub fn media(code: u16) -> Self {
        let [high, low] = code.to_be_bytes();
        Self::new(10, &[high, low])
    }

    pub fn turbo_keys(modifiers: u8, key: u8, per_second: u8) -> Self {
        let [high, low] = pause(per_second);
        Self::new(13, &[modifiers, key, high, low])
    }

    pub fn turbo_click(button: u8, per_second: u8) -> Self {
        let [high, low] = pause(per_second);
        Self::new(14, &[button, high, low])
    }

    /// The content of [`SET_BUTTON`].
    pub fn content(&self, memory: u8, button: u8, layer: u8) -> [u8; 10] {
        let [a, b, c, d, e] = self.data;
        [memory, button, layer, self.kind, self.size, a, b, c, d, e]
    }

    /// From the answer to [`GET_BUTTON`]. The byte for the layer is not reliable there.
    pub fn read(content: &[u8]) -> Option<Self> {
        let size = *content.get(4)?;
        let mut data = [0; 5];
        for (to, from) in data.iter_mut().zip(content.get(5..10)?).take(size.into()) {
            *to = *from;
        }
        Some(Self { kind: content[3], size, data })
    }
}

/// The milliseconds between two presses.
fn pause(per_second: u8) -> [u8; 2] {
    (1000 / u16::from(per_second.max(1))).to_be_bytes()
}

/// The steps of the sensitivity that a button goes through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stages {
    /// The number of the one in use, from 1.
    pub active: u8,
    pub dpi: Vec<u16>,
}

impl Stages {
    pub fn message(&self, memory: u8) -> (Command, Vec<u8>) {
        let mut content = vec![memory, self.active, self.dpi.len() as u8];
        for (id, dpi) in (1..).zip(&self.dpi) {
            let [high, low] = dpi.to_be_bytes();
            content.extend([id, high, low, high, low, 0, 0]);
        }
        (Command { size: content.len() as u8, ..SET_STAGES }, content)
    }

    pub fn read(content: &[u8]) -> Option<Self> {
        let (active, count) = (*content.get(1)?, *content.get(2)?);
        let stages = content.get(3..)?.as_chunks::<7>().0;
        let mut dpi = Vec::new();
        for stage in stages.iter().take(count.into()) {
            dpi.push(u16::from_be_bytes([stage[1], stage[2]]));
        }
        (dpi.len() == usize::from(count)).then_some(Self { active, dpi })
    }
}

/// What the mouse tells by itself, on an input device of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The sensitivity changed.
    Dpi(u16),
    /// The mouse went to sleep or woke up.
    Connected(bool),
    /// In percent.
    Battery { level: u8, charging: bool },
}

impl Event {
    /// The number of these reports.
    pub const REPORT: u8 = 5;

    pub fn read(report: &[u8]) -> Option<Self> {
        match *report {
            [Self::REPORT, 2, high, low, ..] => Some(Self::Dpi(u16::from_be_bytes([high, low]))),
            [Self::REPORT, 9, state @ (2 | 3), ..] => Some(Self::Connected(state == 3)),
            [Self::REPORT, 49, level, charging, ..] => {
                Some(Self::Battery { level: percent(level), charging: charging == 1 })
            }
            _ => None,
        }
    }
}

/// The mouse measures its battery in steps from 0 to 255.
pub fn percent(level: u8) -> u8 {
    (f32::from(level) / 2.55).round() as u8
}

/// The other way round, for the level that counts as low.
pub fn from_percent(percent: u8) -> u8 {
    (f32::from(percent.min(100)) * 2.55).round() as u8
}
