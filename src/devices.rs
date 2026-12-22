//! The models that this program knows.
//!
//! A mouse that takes the same messages only needs an entry in [`MICE`], and a headset with THX Spatial Audio one in
//! [`HEADSETS`]. README.md tells where the numbers come from. A device of another kind needs a list of its own here,
//! and a thread that looks after it (see `main.rs`).

use crate::action::Click;
use crate::hid;

/// Razer's number among the makers of USB devices.
pub const RAZER: u16 = 0x1532;

pub struct MouseModel {
    /// What the settings file calls it.
    pub id: &'static str,
    pub name: &'static str,
    /// Its number, or that of its receiver.
    pub product: u16,
    /// What Synapse calls it in its own files.
    pub synapse: u16,
    /// The number that its messages have. Newer mice take any up to 1F, and others want 3F or FF. Synapse counts from 0
    /// to 1E, so with 1F both can tell theirs apart.
    pub transaction: u8,
    /// Every button that can do something else, in the order of the settings window.
    pub buttons: &'static [Button],
    pub lowest_dpi: u16,
    pub highest_dpi: u16,
    pub dpi_step: u16,
    /// How many steps of the sensitivity it can keep.
    pub stages: usize,
    /// How often it can report where it is, in times per second.
    pub polling: &'static [u16],
    /// The number of its sensor, if it can be told when a lifted mouse stops moving the pointer.
    pub sensor: Option<u8>,
    /// Whether it has a battery.
    pub wireless: bool,
    /// The input devices that it consists of: the one that takes messages, the one with the media keys, and the one
    /// that tells what happens to it.
    pub messages: &'static str,
    pub media_keys: &'static str,
    pub events: &'static str,
}

/// One of a mouse's buttons, or a direction of its wheel.
pub struct Button {
    /// What the settings file calls it.
    pub id: &'static str,
    pub name: &'static str,
    /// Its number in the messages.
    pub code: u8,
    /// What Synapse calls it in its own files.
    pub synapse: &'static str,
    /// What it does when nothing else was chosen.
    pub usual: Usual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usual {
    Click(Click),
    /// Goes to the next step of the sensitivity.
    CycleDpi,
}

const fn click(id: &'static str, name: &'static str, code: u8, synapse: &'static str, usual: Click) -> Button {
    Button { id, name, code, synapse, usual: Usual::Click(usual) }
}

pub static MICE: &[MouseModel] = &[MouseModel {
    id: "basilisk-x-hyperspeed",
    name: "Basilisk X HyperSpeed",
    product: 0x0083,
    synapse: 131,
    transaction: 0x1f,
    buttons: &[
        click("left", "Left button", 1, "LeftClick", Click::Left),
        click("right", "Right button", 2, "RightClick", Click::Right),
        click("wheel", "Wheel button", 3, "ScrollButton", Click::Wheel),
        click("wheel-up", "Wheel up", 9, "ScrollUp", Click::ScrollUp),
        click("wheel-down", "Wheel down", 10, "ScrollDown", Click::ScrollDown),
        click("back", "Back button", 4, "Button4", Click::Back),
        click("forward", "Forward button", 5, "Button5", Click::Forward),
        Button { id: "dpi", name: "DPI button", code: 0x60, synapse: "DKM_SB_03", usual: Usual::CycleDpi },
    ],
    lowest_dpi: 100,
    highest_dpi: 16_000,
    dpi_step: 50,
    stages: 5,
    polling: &[125, 500, 1000],
    sensor: Some(4),
    wireless: true,
    messages: "mi_00",
    media_keys: "mi_01&col02",
    events: "mi_01&col05",
}];

pub struct HeadsetModel {
    pub id: &'static str,
    pub name: &'static str,
    pub product: u16,
    pub synapse: u16,
    /// The input device that takes messages.
    pub messages: &'static str,
    /// The part of the sound card for games and films. The other part is made for voices.
    pub game: &'static str,
    pub chat: &'static str,
    /// The message that sets how loud your own voice is, without its last byte, and the highest value of that.
    pub sidetone: (&'static [u8], u8),
}

pub static HEADSETS: &[HeadsetModel] = &[HeadsetModel {
    id: "kraken-tournament-edition",
    name: "Kraken Tournament Edition",
    product: 0x0520,
    synapse: 1312,
    messages: "mi_05&col01",
    game: "MI_03",
    chat: "MI_00",
    sidetone: (&[0x04, 0x40, 0x01, 0x12, 0x77], 15),
}];

impl MouseModel {
    pub fn is_connected(&self) -> bool {
        !hid::find(RAZER, self.product, self.messages).is_empty()
    }

    pub fn button(&self, id: &str) -> Option<&Button> {
        self.buttons.iter().find(|button| button.id == id)
    }
}

impl HeadsetModel {
    pub fn is_connected(&self) -> bool {
        !hid::find(RAZER, self.product, self.messages).is_empty()
    }
}
