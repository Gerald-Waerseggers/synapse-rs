//! The box in the headset's cable. It takes a few messages besides the sound.

use std::fs::File;
use std::io::{Read, Write};
use std::time::Duration;

use crate::devices::{HeadsetModel, RAZER};
use crate::hid::{self, Access};
use crate::settings::Level;
use crate::{Result, hid::Layout};

pub struct Dac {
    model: &'static HeadsetModel,
    path: String,
}

/// The question for the version of its firmware: two bytes from address 0030.
const FIRMWARE: [u8; 5] = [0x04, 0x20, 0x02, 0x00, 0x30];
/// The number of the reports with an answer.
const ANSWER: u8 = 5;

impl Dac {
    pub fn find(model: &'static HeadsetModel) -> Option<Self> {
        let path = hid::find(RAZER, model.product, model.messages).into_iter().next()?;
        Some(Self { model, path })
    }

    fn open(&self) -> Result<(File, usize)> {
        let device = hid::open(&self.path, Access::Write)?;
        let layout = Layout::of(&device).ok_or("Windows does not know this device's reports")?;
        Ok((device, layout.output_size))
    }

    fn send(&self, message: &[u8]) -> Result<()> {
        let (mut device, size) = self.open()?;
        let mut report = message.to_vec();
        report.resize(size.max(message.len()), 0);
        device.write_all(&report).map_err(|error| format!("The headset did not take this: {error}"))
    }

    /// Sets how loud your own voice is. The headset cannot say what is set, and forgets it without power.
    pub fn set_sidetone(&self, sidetone: Level) -> Result<()> {
        self.send(&sidetone_message(self.model, sidetone))
    }

    /// The version of its firmware, such as 0.90. It answers with the lower half first.
    pub fn firmware(&self) -> Option<String> {
        let (sender, answer) = std::sync::mpsc::channel();
        let mut device = hid::open(&self.path, Access::Read).ok()?;
        let size = Layout::of(&device)?.input_size;
        let reader = std::thread::spawn(move || {
            let mut report = vec![0; size];
            if device.read(&mut report).is_ok_and(|size| size > 2) && report[0] == ANSWER {
                _ = sender.send(format!("{:X}.{:02X}", report[2], report[1]));
            }
        });
        let version = self.send(&FIRMWARE).ok().and_then(|()| answer.recv_timeout(Duration::from_millis(500)).ok());
        hid::stop_reading(reader);
        version
    }
}

/// The last byte is how loud it is, in few steps.
fn sidetone_message(model: &HeadsetModel, sidetone: Level) -> Vec<u8> {
    let (start, highest) = model.sidetone;
    let level = if sidetone.on { f32::from(sidetone.level.min(100)) * f32::from(highest) / 100.0 } else { 0.0 };
    [start, &[level.round() as u8]].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::HEADSETS;

    #[test]
    fn the_sidetone_has_sixteen_steps() {
        let message = |on, level| sidetone_message(&HEADSETS[0], Level { on, level });
        // This is what Synapse sends for 60.
        assert_eq!(message(true, 60), [0x04, 0x40, 0x01, 0x12, 0x77, 9]);
        assert_eq!(message(true, 100)[5], 15);
        assert_eq!(message(true, 0)[5], 0);
        assert_eq!(message(false, 60)[5], 0);
    }
}
