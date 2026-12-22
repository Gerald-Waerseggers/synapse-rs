//! Windows Sonic for Headphones, the surround sound that comes with Windows. It works with every output.

use windows::Media::Audio::{
    SetDefaultSpatialAudioFormatStatus as Status, SpatialAudioDeviceConfiguration, SpatialAudioFormatSubtype,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;

use crate::Result;

/// What the settings window calls it.
pub const NAME: &str = "Windows Sonic";
/// No surround sound.
const NONE: &str = "{00000000-0000-0000-0000-000000000000}";

/// How it is for an output, by the name that Windows has for it.
pub fn is_on(output: &str) -> bool {
    let format = || open(output)?.DefaultSpatialAudioFormat();
    let sonic = SpatialAudioFormatSubtype::WindowsSonic();
    format().is_ok_and(|format| sonic.is_ok_and(|sonic| is_same(&format, &sonic)))
}

/// Switches it on or off for an output, by the name that Windows has for it. Another kind of surround sound, which
/// somebody chose in Windows, only goes away when this one is switched on.
pub fn set(output: &str, on: bool) -> Result<()> {
    let set = || {
        let output = open(output)?;
        let sonic = SpatialAudioFormatSubtype::WindowsSonic()?;
        let is_on = is_same(&output.DefaultSpatialAudioFormat()?, &sonic);
        if is_on == on {
            return Ok(Status::Succeeded);
        }
        if on && !output.IsSpatialAudioFormatSupported(&sonic)? {
            return Ok(Status::NotSupportedOnAudioEndpoint);
        }
        let wish = if on { sonic } else { NONE.into() };
        output.SetDefaultSpatialAudioFormatAsync(&wish)?.join()?.Status()
    };
    match set() {
        Ok(Status::Succeeded) => Ok(()),
        Ok(Status::NotSupportedOnAudioEndpoint) => Err(format!("This output cannot have {NAME}")),
        Ok(Status(code)) => Err(format!("Windows did not change {NAME} ({code})")),
        Err(error) => Err(format!("Windows did not change {NAME}: {}", error.message())),
    }
}

fn open(output: &str) -> windows::core::Result<SpatialAudioDeviceConfiguration> {
    // It is no problem if this thread did so before.
    _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let output = format!(r"\\?\SWD#MMDEVAPI#{output}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}");
    SpatialAudioDeviceConfiguration::GetForDeviceId(&HSTRING::from(output))
}

fn is_same(one: &HSTRING, other: &HSTRING) -> bool {
    one.to_string_lossy().eq_ignore_ascii_case(&other.to_string_lossy())
}
