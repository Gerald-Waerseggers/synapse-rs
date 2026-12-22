//! What the running program knows about the devices. It writes that to `status.toml` next to the settings, where the
//! settings window reads it, so that only one program talks to the devices.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::lifecycle;

/// Only devices that are plugged in are in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Status {
    pub mice: BTreeMap<String, Mouse>,
    pub headsets: BTreeMap<String, Headset>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Mouse {
    /// The profile in use, which may be that of a program.
    pub profile: String,
    pub firmware: String,
    pub is_awake: bool,
    /// In percent.
    pub battery: Option<u8>,
    pub is_charging: bool,
    pub is_low: bool,
    pub dpi: Option<u16>,
    /// What went wrong, if something did.
    pub problem: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Headset {
    /// Only for one that somebody put together. The models have theirs in [`crate::devices`].
    pub name: String,
    pub profile: String,
    pub firmware: String,
    /// The surround mode in use, which may be that of a program.
    pub mode: String,
    pub sidetone_problem: String,
    pub sound_problem: String,
    pub microphone_problem: String,
}

/// Where everybody writes down what they know.
pub struct Board {
    file: Option<PathBuf>,
    status: Mutex<Status>,
}

fn path(settings: &Path) -> PathBuf {
    settings.with_file_name("status.toml")
}

impl Board {
    pub fn new(settings: Option<&Path>) -> Self {
        Self { file: settings.map(path), status: Mutex::default() }
    }

    pub fn change(&self, change: impl FnOnce(&mut Status)) {
        let mut status = self.status.lock().unwrap_or_else(|broken| broken.into_inner());
        let before = status.clone();
        change(&mut status);
        if *status == before {
            return;
        }
        if let (Some(file), Ok(text)) = (&self.file, toml::to_string(&*status)) {
            let new = file.with_extension("new-status");
            // Without the file only the window knows less.
            _ = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, file));
        }
        lifecycle::refresh();
    }

    pub fn read(&self) -> Status {
        self.status.lock().unwrap_or_else(|broken| broken.into_inner()).clone()
    }

    /// Takes the file away, because soon nobody keeps it up to date.
    pub fn close(&self) {
        if let Some(file) = &self.file {
            _ = std::fs::remove_file(file);
        }
    }
}

/// What the running program wrote down last.
pub fn load(settings: &Path) -> Status {
    let text = std::fs::read_to_string(path(settings)).unwrap_or_default();
    toml::from_str(&text).unwrap_or_default()
}
