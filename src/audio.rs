//! Headsets and other devices as sound cards of Windows: their outputs, their microphones, and how loud they are.

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{GUID, HSTRING, Result};

use crate::devices::{HEADSETS, HeadsetModel, RAZER};
use crate::settings::Part;

/// One of the outputs of a headset, or its microphone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// What Windows calls it.
    pub id: String,
    pub kind: Kind,
    /// Whether THX is installed for it.
    pub has_thx: bool,
    /// The file with THX's settings, which only outputs have.
    pub settings: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Game,
    Chat,
    Microphone,
}

/// The device that an endpoint belongs to, such as `{1}.USB\VID_1532&PID_0520&MI_03\...`.
const DEVICE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc), pid: 2 };
/// Such as "Speakers (Razer Kraken Tournament Edition - Game)".
const NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
const THX: GUID = GUID::from_u128(0xd5e8f0ab_4de6_4d91_ab21_68868dda6a4a);
const THX_KIND: PROPERTYKEY = PROPERTYKEY { fmtid: THX, pid: 0 };
const THX_SETTINGS: PROPERTYKEY = PROPERTYKEY { fmtid: THX, pid: 1 };

fn devices() -> Result<IMMDeviceEnumerator> {
    unsafe {
        // It is no problem if this thread did so before.
        _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
}

/// An output or a microphone, by the name that Windows has for it.
pub fn device(id: &str) -> Result<IMMDevice> {
    unsafe { devices()?.GetDevice(&HSTRING::from(id)) }
}

/// Looks at all outputs and microphones that are there now.
fn find<T>(look: impl Fn(&IMMDevice, EDataFlow) -> Result<Option<T>>) -> Vec<T> {
    let find = || {
        let devices = devices()?;
        let mut found = Vec::new();
        for flow in [eRender, eCapture] {
            let list = unsafe { devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)? };
            for index in 0..unsafe { list.GetCount()? } {
                let device = unsafe { list.Item(index)? };
                // Another sound card may be about to disappear.
                found.extend(look(&device, flow).ok().flatten());
            }
        }
        Ok::<_, windows::core::Error>(found)
    };
    find().unwrap_or_default()
}

/// The parts of a headset that are there now.
pub fn endpoints(model: &HeadsetModel) -> Vec<Endpoint> {
    find(|device, flow| endpoint(device, flow, model))
}

/// The same for a headset that has no model yet: for each part its name, the device that it belongs to, and the file
/// with THX's settings.
pub fn describe(product: u16) -> Vec<(String, String, String)> {
    find(|device, _| {
        let properties = unsafe { device.OpenPropertyStore(STGM_READ)? };
        let place = text(&properties, &DEVICE);
        Ok(is_of(&place, product).then(|| (text(&properties, &NAME), place, text(&properties, &THX_SETTINGS))))
    })
}

/// An output or a microphone of any device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub is_microphone: bool,
    pub part: Part,
}

/// All that are there now, except for those of the headsets that are known.
pub fn others() -> Vec<Found> {
    find(|device, flow| {
        let properties = unsafe { device.OpenPropertyStore(STGM_READ)? };
        let place = text(&properties, &DEVICE);
        let is_known = HEADSETS.iter().any(|model| is_of(&place, model.product));
        let part = Part { name: without_number(&text(&properties, &NAME)), id: id(device)?, device: hardware(&place) };
        Ok((!is_known).then_some(Found { is_microphone: flow == eCapture, part }))
    })
}

/// What Windows calls an output or a microphone now. When it was plugged in somewhere else, that is not what it was.
pub fn find_part(part: &Part, is_microphone: bool, found: &[Found]) -> Option<String> {
    let found = || found.iter().filter(|other| other.is_microphone == is_microphone).map(|other| &other.part);
    let of_device = || found().filter(|other| !part.device.is_empty() && other.device == part.device);
    let is_only_one = of_device().count() == 1;
    let same = found().find(|other| other.id == part.id);
    let same = same.or_else(|| of_device().find(|other| other.name == part.name));
    same.or_else(|| of_device().next().filter(|_| is_only_one)).map(|other| other.id.clone())
}

/// The kind of device, without what tells where it is plugged in: `USB\VID_06CB&PID_1595&MI_00` from
/// `{1}.USB\VID_06CB&PID_1595&MI_00\9&2C49698F&0&0000`.
fn hardware(place: &str) -> String {
    let place = place.split_once("}.").map_or(place, |(_, place)| place);
    place.rsplit_once('\\').map_or(place, |(device, _)| device).to_uppercase()
}

/// Windows counts devices of the same kind, as in "Headset (2- CX31993)". The number may be another one tomorrow.
fn without_number(name: &str) -> String {
    let short = || {
        let (before, card) = name.split_once(" (")?;
        let (number, card) = card.split_once("- ")?;
        let is_number = !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit());
        is_number.then(|| format!("{before} ({card}"))
    };
    short().unwrap_or_else(|| name.to_owned())
}

/// Whether something belongs to the product of Razer with this number.
fn is_of(place: &str, product: u16) -> bool {
    place.to_uppercase().contains(&format!("VID_{RAZER:04X}&PID_{product:04X}"))
}

fn endpoint(device: &IMMDevice, flow: EDataFlow, model: &HeadsetModel) -> Result<Option<Endpoint>> {
    let properties = unsafe { device.OpenPropertyStore(STGM_READ)? };
    let place = text(&properties, &DEVICE).to_uppercase();
    if !is_of(&place, model.product) {
        return Ok(None);
    }
    let kind = match flow == eCapture {
        true => Kind::Microphone,
        false if place.contains(model.game) => Kind::Game,
        false if place.contains(model.chat) => Kind::Chat,
        false => return Ok(None),
    };
    let has_thx = !text(&properties, &THX_KIND).is_empty();
    let settings = Some(text(&properties, &THX_SETTINGS)).filter(|path| !path.is_empty());
    Ok(Some(Endpoint { id: id(device)?, kind, has_thx, settings }))
}

fn text(properties: &IPropertyStore, key: &PROPERTYKEY) -> String {
    unsafe { properties.GetValue(key) }.map(|value| value.to_string()).unwrap_or_default()
}

fn id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let id = device.GetId()?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0.cast()));
        Ok(text)
    }
}

/// How loud an output or a microphone is.
#[derive(Clone)]
pub struct Volume(IAudioEndpointVolume);

impl Volume {
    /// By the name that Windows has for the device.
    pub fn of(id: &str) -> Result<Self> {
        unsafe { device(id)?.Activate(CLSCTX_ALL, None) }.map(Self)
    }

    /// The microphone that Windows gives to programs that do not ask for another one.
    pub fn of_usual_microphone() -> Result<Self> {
        Self::of_usual(eCapture)
    }

    pub fn of_usual_output() -> Result<Self> {
        Self::of_usual(eRender)
    }

    fn of_usual(flow: EDataFlow) -> Result<Self> {
        let device = unsafe { devices()?.GetDefaultAudioEndpoint(flow, eConsole)? };
        unsafe { device.Activate(CLSCTX_ALL, None) }.map(Self)
    }

    /// From 0 to 1, as Windows shows it.
    pub fn level(&self) -> Result<f32> {
        unsafe { self.0.GetMasterVolumeLevelScalar() }
    }

    pub fn set_level(&self, level: f32) -> Result<()> {
        unsafe { self.0.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null()) }
    }

    pub fn is_muted(&self) -> Result<bool> {
        unsafe { self.0.GetMute() }.map(|is_muted| is_muted.as_bool())
    }

    pub fn mute(&self, on: bool) -> Result<()> {
        unsafe { self.0.SetMute(on, std::ptr::null()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_found_again_at_another_port() {
        let place = r"{1}.USB\VID_06cb&PID_1595&MI_00\9&2C49698F&0&0000";
        assert_eq!(hardware(place), r"USB\VID_06CB&PID_1595&MI_00");
        assert_eq!(without_number("Headset (2- CX31993+MAX97220 HiFiAudio)"), "Headset (CX31993+MAX97220 HiFiAudio)");
        assert_eq!(without_number("Speakers (High- End)"), "Speakers (High- End)");

        let part =
            |id: &str, device: &str, name: &str| Part { name: name.into(), id: id.into(), device: device.into() };
        let found =
            |is_microphone, id: &str, device: &str, name: &str| Found { is_microphone, part: part(id, device, name) };
        let all = [
            found(false, "a", "X", "Headset"),
            found(true, "b", "X", "Headset"),
            found(false, "c", "Y", "Speakers"),
            found(false, "d", "Y", "Digital"),
        ];
        let id = |one: Part, is_microphone| find_part(&one, is_microphone, &all);
        assert_eq!(id(part("a", "X", "Headset"), false).as_deref(), Some("a"));
        assert_eq!(id(part("old", "X", "Headset"), true).as_deref(), Some("b"));
        // Somebody gave it another name in Windows.
        assert_eq!(id(part("old", "X", "Phones"), false).as_deref(), Some("a"));
        assert_eq!(id(part("old", "Y", "Digital"), false).as_deref(), Some("d"));
        // It could be either of them.
        assert_eq!(id(part("old", "Y", "Phones"), false), None);
        assert_eq!(id(part("old", "", "Headset"), false), None);
    }
}
