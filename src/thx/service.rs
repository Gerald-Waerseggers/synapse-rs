//! The parts of the THX service that are only reachable through COM: which output it looks after, and the microphone.
//!
//! The service can hang, and then a call to it never comes back. So each one has its own thread, which is left alone
//! when it takes too long. The service's third interface, for the surround settings, is not used on purpose: it brings
//! the service down when no device was chosen before.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::core::{GUID, HRESULT};
use windows_core::{IUnknown, IUnknown_Vtbl, interface};

use super::wide;
use crate::Result;

/// How long all calls together may take. Windows may have to wake the service first.
const PATIENCE: Duration = Duration::from_secs(5);

/// How many calls have not come back.
static HANGING: AtomicUsize = AtomicUsize::new(0);

const NO_ANSWER: &str = "The THX service does not answer. A restart of the PC helps";

fn within(work: impl FnOnce() -> windows::core::Result<()> + Send + 'static) -> Result<()> {
    if HANGING.load(Ordering::SeqCst) > 0 {
        return Err(NO_ANSWER.into());
    }
    let (done, wait) = mpsc::channel();
    HANGING.fetch_add(1, Ordering::SeqCst);
    thread::spawn(move || {
        // It is no problem that nobody ends this: the thread does.
        _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let result = work();
        HANGING.fetch_sub(1, Ordering::SeqCst);
        _ = done.send(result);
    });
    match wait.recv_timeout(PATIENCE) {
        Ok(result) => result.map_err(|error| format!("The THX service refused this: {}", error.message())),
        Err(_) => Err(NO_ANSWER.into()),
    }
}

const AUDIO_SESSION: GUID = GUID::from_u128(0x5c44f713_fe03_4ce9_9061_1e3e02797ef7);
const SETTINGS: GUID = GUID::from_u128(0x087e4db6_0519_4a63_9099_9201915e1371);

// What is not used here only has a name so that the others are in the right place.

#[interface("a180b981-2468-4973-9083-6c22f14a9743")]
unsafe trait AudioSession: IUnknown {
    unsafe fn start(&self, process: u32) -> HRESULT;
    unsafe fn unused_4(&self) -> HRESULT;
    unsafe fn unused_5(&self) -> HRESULT;
    unsafe fn unused_6(&self) -> HRESULT;
    unsafe fn unused_7(&self) -> HRESULT;
    unsafe fn output_device(&self, id: *mut [u16; 80]) -> HRESULT;
    unsafe fn input_device(&self, id: *mut [u16; 80]) -> HRESULT;
    unsafe fn set_output_device(
        &self,
        id: *const [u16; 80],
        kind: u32,
        settings: *const [u16; 260],
        is_usual: i32,
    ) -> HRESULT;
}

#[interface("392375ff-8204-4a26-b4c5-af4b71aca729")]
unsafe trait Settings: IUnknown {
    unsafe fn start(&self, process: u32) -> HRESULT;
    unsafe fn unused_4(&self) -> HRESULT;
    unsafe fn unused_5(&self) -> HRESULT;
    unsafe fn unused_6(&self) -> HRESULT;
    unsafe fn unused_7(&self) -> HRESULT;
    unsafe fn unused_8(&self) -> HRESULT;
    unsafe fn unused_9(&self) -> HRESULT;
    unsafe fn unused_10(&self) -> HRESULT;
    unsafe fn unused_11(&self) -> HRESULT;
    unsafe fn unused_12(&self) -> HRESULT;
    unsafe fn output_device(&self, id: *mut [u16; 80]) -> HRESULT;
    unsafe fn unused_14(&self) -> HRESULT;
    unsafe fn input_device(&self, id: *mut [u16; 80]) -> HRESULT;
    unsafe fn set_input_device(&self, id: *const [u16; 80]) -> HRESULT;
    unsafe fn unused_17(&self) -> HRESULT;
    unsafe fn unused_18(&self) -> HRESULT;
    unsafe fn unused_19(&self) -> HRESULT;
    unsafe fn unused_20(&self) -> HRESULT;
    unsafe fn unused_21(&self) -> HRESULT;
    unsafe fn unused_22(&self) -> HRESULT;
    unsafe fn gains(&self, gains: *mut [f32; 10]) -> HRESULT;
    unsafe fn set_gains(&self, gains: *const [f32; 10]) -> HRESULT;
    unsafe fn parameter(&self, number: u32, value: *mut f32) -> HRESULT;
    unsafe fn set_parameter(&self, number: u32, value: f32) -> HRESULT;
}

/// The headset is a "VSHP" to the service, and this is the number for that.
const HEADPHONES: u32 = 3;

/// Tells the service to look after this output, whose settings are in this file. It stays the one it was in Windows.
pub fn use_output(id: &str, settings: &str) -> Result<()> {
    let (id, settings) = (wide::<80>(id)?, wide::<260>(settings)?);
    within(move || unsafe {
        let session: AudioSession = CoCreateInstance(&AUDIO_SESSION, None, CLSCTX_LOCAL_SERVER)?;
        session.start(std::process::id()).ok()?;
        session.set_output_device(&id, HEADPHONES, &settings, 0).ok()
    })
}

/// Sets which microphone the other calls are about.
unsafe fn use_input(settings: &Settings, id: &[u16; 80]) -> windows::core::Result<()> {
    let mut current = [0; 80];
    unsafe {
        settings.input_device(&mut current).ok()?;
        if current == *id { Ok(()) } else { settings.set_input_device(id).ok() }
    }
}

/// Sets the effects for this microphone, by their numbers, and the gains of its equalizer in dB.
pub fn set_microphone(id: &str, parameters: &[(u32, f32)], gains: [f32; 10]) -> Result<()> {
    let (id, parameters) = (wide::<80>(id)?, parameters.to_vec());
    within(move || unsafe {
        let settings: Settings = CoCreateInstance(&SETTINGS, None, CLSCTX_LOCAL_SERVER)?;
        settings.start(std::process::id()).ok()?;
        use_input(&settings, &id)?;
        for (number, value) in parameters {
            let mut now = f32::NAN;
            settings.parameter(number, &mut now).ok()?;
            if now != value {
                settings.set_parameter(number, value).ok()?;
            }
        }
        let mut now = [f32::NAN; 10];
        settings.gains(&mut now).ok()?;
        if now != gains {
            settings.set_gains(&gains).ok()?;
        }
        Ok(())
    })
}
