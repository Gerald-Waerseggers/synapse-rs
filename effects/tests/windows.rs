//! Does with the library what Windows does: makes an object, tells it which device it is for, and hands it the sound.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use synapse_rs::effects;
use synapse_rs::settings::{Level, Microphone, Sound, SoundEqualizer};
use synapse_rs_effects::{DllCanUnloadNow, DllGetClassObject};
use windows::Win32::Foundation::{E_NOINTERFACE, HANDLE, S_FALSE, S_OK};
use windows::Win32::Media::Audio::Apo::{
    APO_BUFFER_FLAGS, APO_CONNECTION_BUFFER_TYPE_EXTERNAL, APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY,
    APOInitBaseStruct, APOInitSystemEffects2, BUFFER_SILENT, BUFFER_VALID, IAudioMediaType, IAudioMediaType_Impl,
    IAudioProcessingObject, IAudioProcessingObjectConfiguration, IAudioProcessingObjectRT, IAudioSystemEffects,
    IAudioSystemEffects2, UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Media::Audio::{PKEY_AudioEndpoint_GUID, WAVEFORMATEX};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoTaskMemFree, IClassFactory};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PSCreateMemoryPropertyStore};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, Result, implement};

const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const WHOLE_NUMBERS: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

#[implement(IAudioMediaType)]
struct Format(UNCOMPRESSEDAUDIOFORMAT);

impl IAudioMediaType_Impl for Format_Impl {
    fn IsCompressedFormat(&self) -> Result<windows::core::BOOL> {
        Ok(false.into())
    }

    fn IsEqual(&self, _: windows::core::Ref<IAudioMediaType>) -> Result<u32> {
        Ok(0)
    }

    fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
        std::ptr::null_mut()
    }

    fn GetUncompressedAudioFormat(&self, format: *mut UNCOMPRESSEDAUDIOFORMAT) -> Result<()> {
        unsafe { format.write(self.0) };
        Ok(())
    }
}

fn format(kind: GUID, channels: u32, rate: f32) -> IAudioMediaType {
    Format(UNCOMPRESSEDAUDIOFORMAT {
        guidFormatType: kind,
        dwSamplesPerFrame: channels,
        dwBytesPerSampleContainer: 4,
        dwValidBitsPerSample: 32,
        fFramesPerSecond: rate,
        dwChannelMask: 3,
    })
    .into()
}

fn factory(class: &GUID) -> IClassFactory {
    let mut factory = None;
    unsafe {
        DllGetClassObject(class, &IClassFactory::IID, (&raw mut factory).cast()).unwrap();
    }
    factory.unwrap()
}

/// What Windows tells an effect about its device.
fn introduce(object: &IAudioProcessingObject, class: GUID, guid: &str) -> Result<()> {
    let endpoint: IPropertyStore = unsafe {
        let mut store = std::ptr::null_mut();
        PSCreateMemoryPropertyStore(&IPropertyStore::IID, &mut store)?;
        IPropertyStore::from_raw(store)
    };
    unsafe { endpoint.SetValue(&PKEY_AudioEndpoint_GUID, &PROPVARIANT::from(guid))? };
    let size = size_of::<APOInitSystemEffects2>() as u32;
    let data = APOInitSystemEffects2 {
        APOInit: APOInitBaseStruct { cbSize: size, clsid: class },
        pAPOEndpointProperties: std::mem::ManuallyDrop::new(Some(endpoint)),
        ..Default::default()
    };
    let bytes = unsafe { std::slice::from_raw_parts((&raw const data).cast(), size as usize) };
    let result = unsafe { object.Initialize(bytes) };
    drop(std::mem::ManuallyDrop::into_inner(data.pAPOEndpointProperties));
    result
}

/// An effect that is ready for stereo sound.
struct Effect {
    object: IAudioProcessingObject,
    work: IAudioProcessingObjectRT,
    setup: IAudioProcessingObjectConfiguration,
    frames: usize,
}

const FRAMES: usize = 480;

impl Effect {
    fn new(class: &GUID, guid: &str) -> Self {
        let object: IAudioProcessingObject = unsafe { factory(class).CreateInstance(None) }.unwrap();
        introduce(&object, *class, guid).unwrap();
        let (work, setup) = (object.cast().unwrap(), object.cast().unwrap());
        let effect = Self { object, work, setup, frames: 0 };
        effect.lock(format(FLOAT, 2, 48_000.0), format(FLOAT, 2, 48_000.0)).unwrap();
        effect
    }

    fn lock(&self, from: IAudioMediaType, to: IAudioMediaType) -> Result<()> {
        let [mut from, mut to] = [from, to].map(|format| APO_CONNECTION_DESCRIPTOR {
            Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
            pBuffer: 0,
            u32MaxFrameCount: FRAMES as u32,
            pFormat: std::mem::ManuallyDrop::new(Some(format)),
            u32Signature: 0,
        });
        let result = unsafe { self.setup.LockForProcess(&[&raw const from], &[&raw const to]) };
        unsafe {
            std::mem::ManuallyDrop::drop(&mut from.pFormat);
            std::mem::ManuallyDrop::drop(&mut to.pFormat);
        }
        result
    }

    /// Hands over samples and gets them back in the same place, as Windows does it. Returns whether anything came out.
    fn process(&self, samples: &mut [f32]) -> bool {
        self.hand_over(samples.as_mut_ptr(), samples.as_mut_ptr(), samples.len(), BUFFER_VALID)
    }

    /// The same with another place for what comes out.
    fn process_to(&self, from: &[f32], to: &mut [f32], is_silent: bool) -> bool {
        assert_eq!(from.len(), to.len());
        self.hand_over(from.as_ptr(), to.as_mut_ptr(), to.len(), if is_silent { BUFFER_SILENT } else { BUFFER_VALID })
    }

    fn hand_over(&self, from: *const f32, to: *mut f32, count: usize, flags: APO_BUFFER_FLAGS) -> bool {
        let property = |buffer: *const f32, frames| APO_CONNECTION_PROPERTY {
            pBuffer: buffer as usize,
            u32ValidFrameCount: frames,
            u32BufferFlags: flags,
            u32Signature: 0,
        };
        let (input, mut output) = (property(from, count as u32 / 2), property(to, 0));
        unsafe { self.work.APOProcess(1, &&raw const input, 1, &mut &raw mut output) };
        assert_eq!(output.u32ValidFrameCount, input.u32ValidFrameCount);
        output.u32BufferFlags == BUFFER_VALID
    }

    /// How much louder or quieter a tone comes out, in dB.
    fn change(&mut self, frequency: f32, level: f32) -> f32 {
        let (mut before, mut after) = (0.0, 0.0);
        for round in 0..60 {
            let sample = |frame: usize| {
                let time = (self.frames + frame) as f32 / 48_000.0;
                (std::f32::consts::TAU * frequency * time).sin() * 10_f32.powf(level / 20.0)
            };
            let mut samples: Vec<f32> = (0..FRAMES).flat_map(|frame| [sample(frame); 2]).collect();
            self.frames += FRAMES;
            let power = |samples: &[f32]| samples.iter().map(|sample| sample * sample).sum::<f32>();
            let is_late = round >= 40;
            before += if is_late { power(&samples) } else { 0.0 };
            assert!(self.process(&mut samples));
            after += if is_late { power(&samples) } else { 0.0 };
        }
        10.0 * (after / before).log10()
    }

    /// Waits until the settings have arrived.
    fn wait_for(&mut self, frequency: f32, goal: f32) {
        let start = Instant::now();
        loop {
            let change = self.change(frequency, -40.0);
            if (change - goal).abs() < 0.5 {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "{change} instead of {goal}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// All tests use this folder in place of the one of Windows.
fn folder() -> PathBuf {
    static FOLDER: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let folder = std::env::temp_dir().join(format!("synapse-rs-effects-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // Nothing else reads the environment before this is done, because every test starts with it.
        unsafe { std::env::set_var("ProgramData", &folder) };
        folder
    });
    FOLDER.clone()
}

#[test]
fn everything_in_a_row() {
    let folder = folder();
    interfaces();
    formats();
    settings_arrive();
    silence();
    a_part_of_another_object();
    many_come_and_go();
    // Windows may let go of the library now.
    assert_eq!(DllCanUnloadNow(), S_OK);
    std::fs::remove_dir_all(folder).unwrap();
}

fn interfaces() {
    let mut nothing = std::ptr::null_mut();
    let unknown = GUID::from_u128(1);
    assert!(unsafe { DllGetClassObject(&unknown, &IClassFactory::IID, &mut nothing) }.is_err());
    for class in [&effects::SOUND, &effects::MICROPHONE] {
        let object: IAudioProcessingObject = unsafe { factory(class).CreateInstance(None) }.unwrap();
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        // Whatever it is asked for, it says that it is the same object.
        let own: IUnknown = object.cast().unwrap();
        for other in [
            object.cast::<IAudioProcessingObjectRT>().unwrap().cast::<IUnknown>().unwrap(),
            object.cast::<IAudioProcessingObjectConfiguration>().unwrap().cast().unwrap(),
            object.cast::<IAudioSystemEffects>().unwrap().cast().unwrap(),
            object.cast::<IAudioSystemEffects2>().unwrap().cast().unwrap(),
        ] {
            assert_eq!(own.as_raw(), other.as_raw());
        }
        assert_eq!(object.cast::<IPropertyStore>().unwrap_err().code(), E_NOINTERFACE);
        unsafe {
            let properties = object.GetRegistrationProperties().unwrap();
            assert_eq!(((*properties).clsid, (*properties).Flags.0), (*class, 15));
            CoTaskMemFree(Some(properties.cast()));
            let (mut list, mut count) = (std::ptr::null_mut(), 1);
            object.cast::<IAudioSystemEffects2>().unwrap().GetEffectsList(&mut list, &mut count, HANDLE::default())
        }
        .unwrap();
        assert!(unsafe { object.GetInputChannelCount() }.is_err());
        assert!(unsafe { object.Initialize(&[0; 8]) }.is_err());
    }
}

fn formats() {
    let object: IAudioProcessingObject = unsafe { factory(&effects::SOUND).CreateInstance(None) }.unwrap();
    let is_supported = |other: Option<&IAudioMediaType>, wish: &IAudioMediaType| unsafe {
        object.IsInputFormatSupported(other, wish).is_ok() && object.IsOutputFormatSupported(other, wish).is_ok()
    };
    let stereo = format(FLOAT, 2, 48_000.0);
    assert!(is_supported(None, &stereo) && is_supported(Some(&format(FLOAT, 2, 48_000.0)), &stereo));
    assert!(is_supported(None, &format(FLOAT, 8, 192_000.0)) && is_supported(None, &format(FLOAT, 1, 16_000.0)));
    assert!(!is_supported(Some(&format(FLOAT, 1, 48_000.0)), &stereo));
    assert!(!is_supported(Some(&format(FLOAT, 2, 44_100.0)), &stereo));
    assert!(!is_supported(None, &format(WHOLE_NUMBERS, 2, 48_000.0)));

    let effect = Effect::new(&effects::SOUND, "{00000000-0000-0000-0000-000000000001}");
    assert_eq!(unsafe { effect.object.GetInputChannelCount() }.unwrap(), 2);
    // Only one at a time.
    assert!(effect.lock(format(FLOAT, 2, 48_000.0), format(FLOAT, 2, 48_000.0)).is_err());
    unsafe { effect.setup.UnlockForProcess() }.unwrap();
    assert!(effect.lock(format(FLOAT, 2, 48_000.0), format(FLOAT, 1, 48_000.0)).is_err());
    effect.lock(format(FLOAT, 2, 44_100.0), format(FLOAT, 2, 44_100.0)).unwrap();
    unsafe { effect.setup.UnlockForProcess() }.unwrap();
}

fn settings_arrive() {
    const OUTPUT: &str = "{DAC4F4B2-0000-0000-0000-000000000001}";
    let id = format!("{{0.0.0.00000000}}.{OUTPUT}");
    // There is no folder and no file yet, and then they come.
    let mut effect = Effect::new(&effects::SOUND, OUTPUT);
    assert_eq!(effect.change(1000.0, -40.0), 0.0);
    let mut sound = Sound { equalizer: SoundEqualizer::Custom, ..Default::default() };
    sound.bands[5] = 6;
    effects::write(&id, &sound).unwrap();
    effect.wait_for(1000.0, 6.0);
    let delay = unsafe { effect.object.GetLatency() }.unwrap();
    assert!((1..30_000).contains(&delay), "{delay}");
    sound.bands[5] = -9;
    effects::write(&id, &sound).unwrap();
    effect.wait_for(1000.0, -9.0);
    // A second one starts with what is there.
    Effect::new(&effects::SOUND, OUTPUT).wait_for(1000.0, -9.0);
    // Neither a mistake nor a missing file is a problem.
    let file = effects::file(OUTPUT).unwrap();
    std::fs::write(&file, "equalizer = \"no such thing\"").unwrap();
    effect.wait_for(1000.0, 0.0);
    effects::write(&id, &sound).unwrap();
    effect.wait_for(1000.0, -9.0);
    effects::forget(&id);
    effect.wait_for(1000.0, 0.0);

    // A microphone has other settings.
    const INPUT: &str = "{EDCE0A64-0000-0000-0000-000000000001}";
    let voice = Microphone { gate: true, gate_below: -30, ..Default::default() };
    effects::write(&format!("{{0.0.1.00000000}}.{INPUT}"), &voice).unwrap();
    let mut effect = Effect::new(&effects::MICROPHONE, INPUT);
    assert!(effect.change(300.0, -50.0) < -60.0);
    assert!(effect.change(300.0, -10.0).abs() < 0.5);
}

fn silence() {
    const OUTPUT: &str = "{DAC4F4B2-0000-0000-0000-000000000002}";
    let sound = Sound { bass_boost: Level { on: true, level: 100 }, ..Default::default() };
    effects::write(&format!("{{0.0.0.00000000}}.{OUTPUT}"), &sound).unwrap();
    let mut effect = Effect::new(&effects::SOUND, OUTPUT);
    effect.change(100.0, -20.0);
    // What is in a silent buffer does not count.
    let (junk, mut out) = ([0.7; 2 * FRAMES], [0.3; 2 * FRAMES]);
    assert!(effect.process_to(&junk, &mut out, true));
    assert!(out[2 * FRAMES - 100..].iter().all(|sample| sample.abs() < 0.2));
    let rounds = (0..200).take_while(|_| effect.process_to(&junk, &mut out, true)).count();
    // The end of a sound still comes, and then it is silent too.
    assert!((90..=101).contains(&rounds), "{rounds}");
    // Something that is not in place comes out elsewhere, and what came in stays.
    let quiet = [0.01; 2 * FRAMES];
    assert!(effect.process_to(&quiet, &mut out, false));
    assert!(quiet.iter().all(|sample| *sample == 0.01) && out[2 * FRAMES - 1] != 0.0);
}

/// An object that has an effect as a part of itself, and counts for it.
#[repr(C)]
struct Outer {
    table: &'static IUnknown_Vtbl,
    count: AtomicU32,
}

unsafe extern "system" fn outer_query(this: *mut c_void, wish: *const GUID, result: *mut *mut c_void) -> HRESULT {
    unsafe {
        if *wish != IUnknown::IID {
            *result = std::ptr::null_mut();
            return E_NOINTERFACE;
        }
        *result = this;
        outer_add(this);
    }
    S_OK
}

unsafe extern "system" fn outer_add(this: *mut c_void) -> u32 {
    unsafe { (*this.cast::<Outer>()).count.fetch_add(1, Ordering::SeqCst) + 1 }
}

unsafe extern "system" fn outer_release(this: *mut c_void) -> u32 {
    unsafe { (*this.cast::<Outer>()).count.fetch_sub(1, Ordering::SeqCst) - 1 }
}

fn a_part_of_another_object() {
    static TABLE: IUnknown_Vtbl =
        IUnknown_Vtbl { QueryInterface: outer_query, AddRef: outer_add, Release: outer_release };
    let mut outer = Outer { table: &TABLE, count: AtomicU32::new(1) };
    assert_eq!(outer.table as *const _, &raw const TABLE);
    let whole = (&raw mut outer).cast::<c_void>();
    let count = || unsafe { (*whole.cast::<Outer>()).count.load(Ordering::SeqCst) };
    let factory = factory(&effects::SOUND);
    unsafe {
        let own = IUnknown::from_raw_borrowed(&whole).unwrap();
        // Another object may only ask for the part itself.
        assert!(factory.CreateInstance::<_, IAudioProcessingObject>(own).is_err());
        let part: IUnknown = factory.CreateInstance(own).unwrap();
        assert_ne!(part.as_raw(), whole);
        assert_eq!(count(), 1);
        let object: IAudioProcessingObject = part.cast().unwrap();
        assert_eq!(count(), 2);
        // From outside there is only the whole, which knows nothing of this interface.
        assert_eq!(object.cast::<IUnknown>().unwrap().as_raw(), whole);
        assert!(object.cast::<IAudioProcessingObjectRT>().is_err());
        assert_eq!(part.cast::<IUnknown>().unwrap().as_raw(), part.as_raw());
        drop(object);
        assert_eq!(count(), 1);
    }
}

fn many_come_and_go() {
    const OUTPUT: &str = "{DAC4F4B2-0000-0000-0000-000000000003}";
    let id = format!("{{0.0.0.00000000}}.{OUTPUT}");
    for level in 1..=20 {
        let sound = Sound { bass_boost: Level { on: true, level }, ..Default::default() };
        effects::write(&id, &sound).unwrap();
        let effect = Effect::new(&effects::SOUND, OUTPUT);
        effect.process(&mut [0.1; 2 * FRAMES]);
        // It is not always unlocked before it goes.
        if level % 2 == 0 {
            unsafe { effect.setup.UnlockForProcess() }.unwrap();
        }
    }
}
