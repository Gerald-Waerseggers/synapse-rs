//! Looks after Razer mice and headsets, as Synapse does.
//!
//! * [`settings`] is the file that the settings window writes and the running program follows. [`synapse`] fills it the
//!   first time, from [`leveldb`] and [`json`].
//! * [`devices`] has the models that are known. A similar one only needs an entry there.
//! * [`mouse`] looks after a mouse, by way of [`hid`] and the messages in [`razer`]. [`action`] is what a button can
//!   do, and [`host`] does the part of it that needs the PC, with [`macros`], [`keys`] and [`input`].
//! * [`headset`] looks after a headset: [`dac`] is the box in its cable, [`thx`] the surround sound with the equalizer
//!   and the microphone, [`audio`] finds its parts in Windows, and [`hear`] plays the microphone in the headphones.
//! * [`combo`] looks after an output and a microphone of any other devices, with [`sonic`] for the surround sound and
//!   [`effects`] for the rest.
//! * [`crew`] is how these parts are told what happens. [`lifecycle`] follows the PC, [`foreground`] the program in
//!   use, and [`tray`] is the icon next to the clock. What they know is in [`status`].
//!
//! `docs/SYNAPSE.md` tells how Synapse does all this.

use std::fs::File;
use std::io::Write;
use std::sync::OnceLock;

/// Something with a few choices, each with a name for the window.
macro_rules! choices {
    ($(#[$about:meta])* $name:ident { $($(#[$choice_about:meta])* $choice:ident = $label:literal),+ $(,)? }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $name { $($(#[$choice_about])* $choice),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$choice),+];

            /// What the settings window calls it.
            pub fn label(self) -> &'static str {
                match self { $(Self::$choice => $label),+ }
            }
        }
    };
}

pub mod action;
pub mod audio;
pub mod autostart;
mod bytes;
pub mod combo;
pub mod crew;
pub mod dac;
pub mod devices;
pub mod effects;
pub mod foreground;
pub mod headset;
pub mod hear;
pub mod hid;
pub mod host;
pub mod input;
pub mod json;
pub mod keys;
pub mod leveldb;
pub mod lifecycle;
pub mod macros;
pub mod mouse;
pub mod razer;
mod registry;
pub mod settings;
pub mod sonic;
pub mod status;
pub mod synapse;
pub mod thx;
pub mod tray;

/// Errors are only ever shown, so they are plain text.
pub type Result<T> = std::result::Result<T, String>;

/// Writes a line to `synapse-rs.log`, next to the program. The file starts over each time the program starts.
pub fn log(line: &str) {
    static FILE: OnceLock<Option<File>> = OnceLock::new();
    let file = FILE.get_or_init(|| File::create(std::env::current_exe().ok()?.with_extension("log")).ok());
    if let Some(mut file) = file.as_ref() {
        _ = file.write_all(format!("{} {line}\n", lifecycle::local_time()).as_bytes());
    }
}
