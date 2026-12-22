//! What Windows gets to see: an "audio processing object" that it hands the sound to, about a hundred times a second.
//!
//! Windows may make it a part of another object, which then answers for it. The libraries cannot do that, so the
//! tables of functions are written out here.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

use synapse_rs::effects;
use synapse_rs::settings::{Microphone, Sound};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, HANDLE, S_OK};
use windows::Win32::Media::Audio::Apo::{
    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_FLAG, APO_FLAG_DEFAULT, APO_FLAG_INPLACE,
    APO_REG_PROPERTIES, BUFFER_SILENT, BUFFER_VALID, IAudioMediaType, IAudioProcessingObject,
    IAudioProcessingObject_Vtbl, IAudioProcessingObjectConfiguration, IAudioProcessingObjectConfiguration_Vtbl,
    IAudioProcessingObjectRT, IAudioProcessingObjectRT_Vtbl, IAudioSystemEffects, IAudioSystemEffects_Vtbl,
    IAudioSystemEffects2, IAudioSystemEffects2_Vtbl, UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Media::Audio::PKEY_AudioEndpoint_GUID;
use windows::Win32::System::Com::CoTaskMemAlloc;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface};

use crate::chain::{Chain, Parameters};
use crate::follow::Follower;

/// What Windows gets as errors. The library does not have these.
const NOT_INITIALIZED: HRESULT = HRESULT(0x887d_0002_u32 as i32);
const FORMAT_NOT_SUPPORTED: HRESULT = HRESULT(0x887d_0003_u32 as i32);
const WRONG_CONNECTIONS: HRESULT = HRESULT(0x887d_0007_u32 as i32);
const WRONG_FORMAT: HRESULT = HRESULT(0x887d_0009_u32 as i32);
const LOCKED: HRESULT = HRESULT(0x887d_000a_u32 as i32);

/// Samples as `f32`.
const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// How many of these objects there are. While there is one, Windows has to keep the library.
pub static ALIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Sound,
    Microphone,
}

impl Purpose {
    pub fn of(class: &GUID) -> Option<Self> {
        match *class {
            effects::SOUND => Some(Self::Sound),
            effects::MICROPHONE => Some(Self::Microphone),
            _ => None,
        }
    }

    fn class(self) -> GUID {
        match self {
            Self::Sound => effects::SOUND,
            Self::Microphone => effects::MICROPHONE,
        }
    }

    /// What is to be done according to a file. Without one, or with a mistake in it, that is nothing.
    fn read(self, text: Option<&str>, rate: f32) -> Parameters {
        let text = text.unwrap_or_default();
        let parameters = match self {
            _ if text.is_empty() => None,
            Self::Sound => toml::from_str::<Sound>(text).ok().map(|sound| Parameters::of_sound(&sound, rate)),
            Self::Microphone => {
                toml::from_str::<Microphone>(text).ok().map(|voice| Parameters::of_microphone(&voice, rate))
            }
        };
        parameters.unwrap_or(Parameters::NONE)
    }
}

/// The object. Its first fields are what Windows knows of each interface, and their order is that of the numbers below.
#[repr(C)]
pub struct Effect {
    own: &'static IUnknown_Vtbl,
    object: &'static IAudioProcessingObject_Vtbl,
    real_time: &'static IAudioProcessingObjectRT_Vtbl,
    configuration: &'static IAudioProcessingObjectConfiguration_Vtbl,
    system: &'static IAudioSystemEffects2_Vtbl,
    /// The object that this one is a part of, or its own first field.
    outer: *mut c_void,
    count: AtomicU32,
    purpose: Purpose,
    /// Windows never calls two functions that change this at the same time.
    state: UnsafeCell<State>,
}

const OWN: usize = 0;
const OBJECT: usize = 1;
const REAL_TIME: usize = 2;
const CONFIGURATION: usize = 3;
const SYSTEM: usize = 4;

#[derive(Default)]
struct State {
    file: Option<PathBuf>,
    running: Option<Running>,
}

/// What there is while sound comes.
struct Running {
    chain: Chain,
    channels: usize,
    rate: f32,
    news: Arc<Mutex<Option<Parameters>>>,
    /// For how many frames there has been nothing but silence.
    silent_for: usize,
    _follower: Option<Follower>,
}

impl Effect {
    /// Makes one and asks it for an interface.
    ///
    /// # Safety
    /// `outer` is an object or null, and there is space for the answer at `result`.
    pub unsafe fn create(purpose: Purpose, outer: *mut c_void, wish: *const GUID, result: *mut *mut c_void) -> HRESULT {
        if result.is_null() || wish.is_null() {
            return E_POINTER;
        }
        unsafe {
            *result = std::ptr::null_mut();
            // Another object can only ask for this one, because all others are answered by itself.
            if !outer.is_null() && *wish != IUnknown::IID {
                return E_NOINTERFACE;
            }
            ALIVE.fetch_add(1, Ordering::SeqCst);
            let effect = Box::into_raw(Box::new(Self {
                own: &OWN_TABLE,
                object: &OBJECT_TABLE,
                real_time: &REAL_TIME_TABLE,
                configuration: &CONFIGURATION_TABLE,
                system: &SYSTEM_TABLE,
                outer,
                count: AtomicU32::new(1),
                purpose,
                state: UnsafeCell::default(),
            }));
            if outer.is_null() {
                (*effect).outer = effect.cast();
            }
            let answer = query_own(effect.cast(), wish, result);
            release_own(effect.cast());
            answer
        }
    }

    /// Finds the object from what Windows has of one of its interfaces.
    unsafe fn of<'a, const FIELD: usize>(this: *mut c_void) -> &'a Self {
        unsafe { &*this.cast::<*const c_void>().sub(FIELD).cast() }
    }

    #[allow(clippy::mut_from_ref)]
    unsafe fn state(&self) -> &mut State {
        unsafe { &mut *self.state.get() }
    }
}

unsafe extern "system" fn query_own(this: *mut c_void, wish: *const GUID, result: *mut *mut c_void) -> HRESULT {
    if wish.is_null() || result.is_null() {
        return E_POINTER;
    }
    unsafe {
        let field = match *wish {
            IUnknown::IID => OWN,
            IAudioProcessingObject::IID => OBJECT,
            IAudioProcessingObjectRT::IID => REAL_TIME,
            IAudioProcessingObjectConfiguration::IID => CONFIGURATION,
            IAudioSystemEffects::IID | IAudioSystemEffects2::IID => SYSTEM,
            _ => {
                *result = std::ptr::null_mut();
                return E_NOINTERFACE;
            }
        };
        if field == OWN {
            add_own(this);
        } else {
            add(Effect::of::<OWN>(this).outer);
        }
        *result = this.cast::<*const c_void>().add(field).cast();
        S_OK
    }
}

unsafe extern "system" fn add_own(this: *mut c_void) -> u32 {
    unsafe { Effect::of::<OWN>(this) }.count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release_own(this: *mut c_void) -> u32 {
    let left = unsafe { Effect::of::<OWN>(this) }.count.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        drop(unsafe { Box::from_raw(this.cast::<Effect>()) });
        ALIVE.fetch_sub(1, Ordering::SeqCst);
    }
    left
}

/// The functions that every object has, of any object.
unsafe fn table<'a>(object: *mut c_void) -> &'a IUnknown_Vtbl {
    unsafe { &**object.cast::<*const IUnknown_Vtbl>() }
}

unsafe fn add(object: *mut c_void) -> u32 {
    unsafe { (table(object).AddRef)(object) }
}

// All interfaces but the first one pass these on to the object that this one is a part of.

unsafe extern "system" fn query<const FIELD: usize>(
    this: *mut c_void,
    wish: *const GUID,
    result: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        let outer = Effect::of::<FIELD>(this).outer;
        (table(outer).QueryInterface)(outer, wish, result)
    }
}

unsafe extern "system" fn add_ref<const FIELD: usize>(this: *mut c_void) -> u32 {
    unsafe { add(Effect::of::<FIELD>(this).outer) }
}

unsafe extern "system" fn release<const FIELD: usize>(this: *mut c_void) -> u32 {
    unsafe {
        let outer = Effect::of::<FIELD>(this).outer;
        (table(outer).Release)(outer)
    }
}

const fn common<const FIELD: usize>() -> IUnknown_Vtbl {
    IUnknown_Vtbl { QueryInterface: query::<FIELD>, AddRef: add_ref::<FIELD>, Release: release::<FIELD> }
}

static OWN_TABLE: IUnknown_Vtbl = IUnknown_Vtbl { QueryInterface: query_own, AddRef: add_own, Release: release_own };
static OBJECT_TABLE: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl {
    base__: common::<OBJECT>(),
    Reset: reset,
    GetLatency: latency,
    GetRegistrationProperties: registration,
    Initialize: initialize,
    IsInputFormatSupported: is_format_supported,
    IsOutputFormatSupported: is_format_supported,
    GetInputChannelCount: channel_count,
};
static REAL_TIME_TABLE: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl {
    base__: common::<REAL_TIME>(),
    APOProcess: process,
    CalcInputFrames: same_frames,
    CalcOutputFrames: same_frames,
};
static CONFIGURATION_TABLE: IAudioProcessingObjectConfiguration_Vtbl = IAudioProcessingObjectConfiguration_Vtbl {
    base__: common::<CONFIGURATION>(),
    LockForProcess: lock,
    UnlockForProcess: unlock,
};
static SYSTEM_TABLE: IAudioSystemEffects2_Vtbl = IAudioSystemEffects2_Vtbl {
    base__: IAudioSystemEffects_Vtbl { base__: common::<SYSTEM>() },
    GetEffectsList: effects_list,
};

unsafe extern "system" fn reset(_: *mut c_void) -> HRESULT {
    S_OK
}

/// How much later the sound comes because of this, in steps of 100 ns.
unsafe extern "system" fn latency(this: *mut c_void, time: *mut i64) -> HRESULT {
    if time.is_null() {
        return E_POINTER;
    }
    let running = unsafe { &Effect::of::<OBJECT>(this).state().running };
    let delay = running.as_ref().map_or(0.0, |running| running.chain.delay() as f64 / f64::from(running.rate));
    unsafe { *time = (delay * 1e7) as i64 };
    S_OK
}

/// What Windows can also read in the registry about it.
unsafe extern "system" fn registration(this: *mut c_void, result: *mut *mut APO_REG_PROPERTIES) -> HRESULT {
    if result.is_null() {
        return E_POINTER;
    }
    let mut properties = APO_REG_PROPERTIES {
        clsid: unsafe { Effect::of::<OBJECT>(this) }.purpose.class(),
        Flags: APO_FLAG(APO_FLAG_DEFAULT.0 | APO_FLAG_INPLACE.0),
        szFriendlyName: [0; 256],
        szCopyrightInfo: [0; 256],
        u32MajorVersion: 1,
        u32MinorVersion: 0,
        u32MinInputConnections: 1,
        u32MaxInputConnections: 1,
        u32MinOutputConnections: 1,
        u32MaxOutputConnections: 1,
        u32MaxInstances: u32::MAX,
        u32NumAPOInterfaces: 1,
        iidAPOInterfaceList: [IAudioProcessingObject::IID],
    };
    for (to, from) in properties.szFriendlyName.iter_mut().zip(effects::NAME.encode_utf16()) {
        *to = from;
    }
    unsafe {
        let copy = CoTaskMemAlloc(size_of::<APO_REG_PROPERTIES>()).cast::<APO_REG_PROPERTIES>();
        *result = copy;
        if copy.is_null() {
            return E_OUTOFMEMORY;
        }
        copy.write(properties);
    }
    S_OK
}

/// The part that is the same in every version of what Windows hands over here.
#[repr(C)]
struct Introduction {
    size: u32,
    class: GUID,
    endpoint: *mut c_void,
}

unsafe extern "system" fn initialize(this: *mut c_void, size: u32, data: *const u8) -> HRESULT {
    if data.is_null() || (size as usize) < size_of::<Introduction>() {
        return E_INVALIDARG;
    }
    unsafe {
        let endpoint = (*data.cast::<Introduction>()).endpoint;
        // It says which output or microphone this is for.
        let guid = IPropertyStore::from_raw_borrowed(&endpoint)
            .and_then(|properties| properties.GetValue(&PKEY_AudioEndpoint_GUID).ok())
            .map(|value| value.to_string())
            .filter(|guid| !guid.is_empty());
        Effect::of::<OBJECT>(this).state().file = guid.and_then(|guid| effects::file(&guid));
    }
    S_OK
}

/// How the samples come, if they do in the only way that is known here.
unsafe fn format(kind: Option<&IAudioMediaType>) -> Option<UNCOMPRESSEDAUDIOFORMAT> {
    let mut format = UNCOMPRESSEDAUDIOFORMAT::default();
    unsafe { kind?.GetUncompressedAudioFormat(&mut format) }.ok()?;
    let is_float = format.guidFormatType == FLOAT && format.dwBytesPerSampleContainer == size_of::<f32>() as u32;
    let is_usual =
        (1..=32).contains(&format.dwSamplesPerFrame) && (8000.0..=768_000.0).contains(&format.fFramesPerSecond);
    (is_float && is_usual).then_some(format)
}

unsafe extern "system" fn is_format_supported(
    _: *mut c_void,
    opposite: *mut c_void,
    wish: *mut c_void,
    result: *mut *mut c_void,
) -> HRESULT {
    if wish.is_null() || result.is_null() {
        return E_POINTER;
    }
    unsafe {
        *result = std::ptr::null_mut();
        let Some(format) = format(IAudioMediaType::from_raw_borrowed(&wish)) else { return FORMAT_NOT_SUPPORTED };
        // The sound goes out just as it came in.
        if let Some(opposite) = IAudioMediaType::from_raw_borrowed(&opposite) {
            let is_same = self::format(Some(opposite)).is_some_and(|opposite| {
                opposite.dwSamplesPerFrame == format.dwSamplesPerFrame
                    && opposite.fFramesPerSecond == format.fFramesPerSecond
            });
            if !is_same {
                return FORMAT_NOT_SUPPORTED;
            }
        }
        add(wish);
        *result = wish;
    }
    S_OK
}

unsafe extern "system" fn channel_count(this: *mut c_void, count: *mut u32) -> HRESULT {
    if count.is_null() {
        return E_POINTER;
    }
    match unsafe { &Effect::of::<OBJECT>(this).state().running } {
        Some(running) => unsafe { *count = running.channels as u32 },
        None => return NOT_INITIALIZED,
    }
    S_OK
}

/// There is a list for programs that want to know what is done to the sound. This one keeps to itself.
unsafe extern "system" fn effects_list(_: *mut c_void, list: *mut *mut GUID, count: *mut u32, _: HANDLE) -> HRESULT {
    if list.is_null() || count.is_null() {
        return E_POINTER;
    }
    unsafe { (*list, *count) = (std::ptr::null_mut(), 0) };
    S_OK
}

/// Gets everything ready for the sound.
unsafe extern "system" fn lock(
    this: *mut c_void,
    inputs: u32,
    input: *const *const APO_CONNECTION_DESCRIPTOR,
    outputs: u32,
    output: *const *const APO_CONNECTION_DESCRIPTOR,
) -> HRESULT {
    if (inputs, outputs) != (1, 1) || input.is_null() || output.is_null() {
        return WRONG_CONNECTIONS;
    }
    unsafe {
        let effect = Effect::of::<CONFIGURATION>(this);
        let state = effect.state();
        if state.running.is_some() {
            return LOCKED;
        }
        let Some(from) = format((**input).pFormat.as_ref()) else { return WRONG_FORMAT };
        let Some(to) = format((**output).pFormat.as_ref()) else { return WRONG_FORMAT };
        if from.dwSamplesPerFrame != to.dwSamplesPerFrame || from.fFramesPerSecond != to.fFramesPerSecond {
            return WRONG_FORMAT;
        }
        let (channels, rate, purpose) = (from.dwSamplesPerFrame as usize, from.fFramesPerSecond, effect.purpose);
        let news = Arc::new(Mutex::new(None));
        let follower = state.file.as_ref().and_then(|file| {
            let news = news.clone();
            let tell = move |text: Option<&str>| {
                *news.lock().unwrap_or_else(|broken| broken.into_inner()) = Some(purpose.read(text, rate));
            };
            Follower::start(file.clone(), tell).ok()
        });
        let chain = Chain::new(rate, channels);
        state.running = Some(Running { chain, channels, rate, news, silent_for: 0, _follower: follower });
    }
    S_OK
}

unsafe extern "system" fn unlock(this: *mut c_void) -> HRESULT {
    unsafe { Effect::of::<CONFIGURATION>(this).state() }.running = None;
    S_OK
}

unsafe extern "system" fn same_frames(_: *mut c_void, count: u32) -> u32 {
    count
}

/// Does the work. Nothing in here may wait for anything.
unsafe extern "system" fn process(
    this: *mut c_void,
    _: u32,
    inputs: *const *const APO_CONNECTION_PROPERTY,
    _: u32,
    outputs: *mut *mut APO_CONNECTION_PROPERTY,
) {
    unsafe {
        let (input, output) = (&**inputs, &mut **outputs);
        let state = Effect::of::<REAL_TIME>(this).state();
        (output.u32ValidFrameCount, output.u32BufferFlags) = (input.u32ValidFrameCount, input.u32BufferFlags);
        let Some(running) = &mut state.running else { return };
        match running.news.try_lock() {
            Ok(mut news) => _ = news.take().map(|news| running.chain.set(&news)),
            Err(TryLockError::Poisoned(_) | TryLockError::WouldBlock) => {}
        }
        let frames = input.u32ValidFrameCount as usize;
        let (from, to) = (input.pBuffer as *const f32, output.pBuffer as *mut f32);
        if frames == 0 || from.is_null() || to.is_null() {
            return;
        }
        let count = frames * running.channels;
        match input.u32BufferFlags {
            BUFFER_VALID => {
                running.silent_for = 0;
                if from != to.cast_const() {
                    std::ptr::copy(from, to, count);
                }
            }
            // The end of a sound may still be on its way. After that there is nothing to do.
            BUFFER_SILENT if (running.silent_for as f32) < running.rate => {
                running.silent_for += frames;
                to.write_bytes(0, count);
            }
            _ => return,
        }
        running.chain.process(std::slice::from_raw_parts_mut(to, count));
        output.u32BufferFlags = BUFFER_VALID;
    }
}
