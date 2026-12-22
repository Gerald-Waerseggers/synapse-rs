//! The headset as a sound card of Windows: its outputs, its microphone, and how loud they are.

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

use crate::devices::{HeadsetModel, RAZER};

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
        let is_it = place.to_uppercase().contains(&format!("VID_{RAZER:04X}&PID_{product:04X}"));
        Ok(is_it.then(|| (text(&properties, &NAME), place, text(&properties, &THX_SETTINGS))))
    })
}

fn endpoint(device: &IMMDevice, flow: EDataFlow, model: &HeadsetModel) -> Result<Option<Endpoint>> {
    let properties = unsafe { device.OpenPropertyStore(STGM_READ)? };
    let place = text(&properties, &DEVICE).to_uppercase();
    if !place.contains(&format!("VID_{RAZER:04X}&PID_{:04X}", model.product)) {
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
    pub fn of(endpoint: &Endpoint) -> Result<Self> {
        unsafe { device(&endpoint.id)?.Activate(CLSCTX_ALL, None) }.map(Self)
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
