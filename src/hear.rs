//! Plays the microphone in the headphones: with all its effects, so that you hear yourself as others do, or without
//! them and as soon as possible, for a headset that cannot do that by itself.
//!
//! THX has a switch for the first one too. But that does nothing unless some program uses the microphone, and it plays
//! on the output that Windows has for calls, which may belong to another device.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_UNSUPPORTED_FORMAT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDCLNT_STREAMOPTIONS_RAW, AudioCategory_Other, AudioClientProperties,
    IAudioCaptureClient, IAudioClient3, IAudioRenderClient, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};
use windows::Win32::System::Threading::{AvSetMmThreadCharacteristicsW, CreateEventW, WaitForSingleObject};
use windows::core::{Error, GUID, Owned, w};

use crate::{Result, audio};

/// Samples in a second, if Windows converts them to what the devices use.
const RATE: u32 = 48_000;
/// A sample is an `f32`.
const FLOAT: u16 = 3;
/// What says the same in a longer description, and the number that such a description has.
const FLOATS: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const LONG_FORMAT: u16 = 0xfffe;

/// How you hear yourself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    /// Without any effects, because those take time.
    Plain,
    /// As others hear you.
    WithEffects,
}

/// A microphone that is played, for as long as this exists.
pub struct Hearing {
    controls: Arc<Controls>,
    thread: Option<JoinHandle<Result<()>>>,
}

struct Controls {
    stop: AtomicBool,
    /// The bits of an `f32`.
    gain: AtomicU32,
}

impl Hearing {
    /// Plays a microphone on an output, so many times as loud as it is. Both are named as Windows does.
    pub fn start(microphone: &str, output: &str, voice: Voice, gain: f32) -> Result<Self> {
        let controls = Arc::new(Controls { stop: AtomicBool::new(false), gain: AtomicU32::new(gain.to_bits()) });
        let (started, wait) = mpsc::channel();
        let (microphone, output, shared) = (microphone.to_owned(), output.to_owned(), controls.clone());
        let work = move || play(&microphone, &output, voice, &shared, &started).map_err(|error| problem(&error));
        let hearing = Self { controls, thread: Some(thread::spawn(work)) };
        // If it could not start, there is nothing to wait for.
        if wait.recv().is_ok() { Ok(hearing) } else { hearing.end().and(Err("The microphone cannot be played".into())) }
    }

    pub fn set_gain(&self, gain: f32) {
        self.controls.gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    /// Whether it ended by itself, for example because the headset was unplugged.
    pub fn is_over(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Ends it, and says whether something went wrong before.
    pub fn end(mut self) -> Result<()> {
        self.controls.stop.store(true, Ordering::Relaxed);
        self.thread.take().and_then(|thread| thread.join().ok()).unwrap_or(Ok(()))
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        self.controls.stop.store(true, Ordering::Relaxed);
    }
}

fn problem(error: &Error) -> String {
    match error.code() {
        E_ACCESSDENIED => {
            "Windows does not let programs use the microphone. Its privacy settings can change that".into()
        }
        AUDCLNT_E_DEVICE_IN_USE => "Another program has the microphone or the headset for itself".into(),
        AUDCLNT_E_DEVICE_INVALIDATED => "The headset was unplugged, or changed in Windows".into(),
        code => format!("The microphone cannot be played ({:08X})", code.0),
    }
}

fn play(
    microphone: &str,
    output: &str,
    voice: Voice,
    controls: &Controls,
    started: &Sender<()>,
) -> windows::core::Result<()> {
    let input = Stream::open(microphone, voice == Voice::Plain, None)?;
    // The equalizer and the surround sound are not for your own voice.
    let output = Stream::open(output, true, Some(input.rate))?;
    unsafe {
        let new = Owned::new(CreateEventW(None, false, false, None)?);
        input.client.SetEventHandle(*new)?;
        // The output has to have one too, but what comes from the microphone sets the pace.
        let ready = Owned::new(CreateEventW(None, false, false, None)?);
        output.client.SetEventHandle(*ready)?;
        let from: IAudioCaptureClient = input.client.GetService()?;
        let to: IAudioRenderClient = output.client.GetService()?;
        // Without this other programs could hold it up. It ends with this thread.
        let mut task = 0;
        _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task);

        let size = output.client.GetBufferSize()?;
        let period = input.period.max(output.period);
        // How much silence comes first, so that there is no gap when the next samples take a little longer.
        let silence = (2 * period).min(size);
        // How many samples may wait to be played. If there are more, the voice would come too late.
        let longest = (2 * silence).min(size);
        input.client.Start()?;
        output.client.Start()?;
        _ = started.send(());
        let mut samples = Vec::new();
        let mut gain = 0.0;
        while !controls.stop.load(Ordering::Relaxed) {
            WaitForSingleObject(*new, 200);
            input.read(&from, &mut samples)?;
            let goal = f32::from_bits(controls.gain.load(Ordering::Relaxed));
            for sample in &mut samples {
                // A sudden change would click.
                gain += 0.002 * (goal - gain);
                *sample = (*sample * gain).clamp(-1.0, 1.0);
            }
            let mut waiting = output.client.GetCurrentPadding()?;
            if waiting == 0 {
                _ = to.GetBuffer(silence)?;
                to.ReleaseBuffer(silence, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
                waiting = silence;
            }
            // No two devices have exactly the same speed, so now and then there are too many.
            let room = longest.saturating_sub(waiting) as usize;
            output.write(&to, &samples[samples.len().saturating_sub(room)..])?;
        }
    }
    Ok(())
}

/// A microphone or an output that is open.
struct Stream {
    client: IAudioClient3,
    channels: usize,
    rate: u32,
    /// How many samples come or go at once.
    period: u32,
}

impl Stream {
    /// Opens it, on request without the effects that it has in Windows, and with a certain rate. Not every device can
    /// leave out its effects.
    fn open(id: &str, is_raw: bool, rate: Option<u32>) -> windows::core::Result<Self> {
        let open = |is_raw| {
            let short = Self::open_short(id, is_raw).and_then(|stream| match rate {
                Some(rate) if rate != stream.rate => Err(AUDCLNT_E_UNSUPPORTED_FORMAT.into()),
                _ => Ok(stream),
            });
            short.or_else(|_| Self::open_usual(id, is_raw, rate.unwrap_or(RATE)))
        };
        open(is_raw).or_else(|error| if is_raw { open(false) } else { Err(error) })
    }

    fn client(id: &str, is_raw: bool) -> windows::core::Result<IAudioClient3> {
        unsafe {
            let client: IAudioClient3 = audio::device(id)?.Activate(CLSCTX_ALL, None)?;
            if is_raw {
                client.SetClientProperties(&AudioClientProperties {
                    cbSize: size_of::<AudioClientProperties>() as u32,
                    bIsOffload: false.into(),
                    eCategory: AudioCategory_Other,
                    Options: AUDCLNT_STREAMOPTIONS_RAW,
                })?;
            }
            Ok(client)
        }
    }

    /// With the shortest delay that the driver can do. Then Windows converts nothing. Not every driver can do that.
    fn open_short(id: &str, is_raw: bool) -> windows::core::Result<Self> {
        let client = Self::client(id, is_raw)?;
        unsafe {
            let format = client.GetMixFormat()?;
            let open = || {
                let WAVEFORMATEX { wFormatTag: tag, nChannels: channels, nSamplesPerSec: rate, .. } = *format;
                let kind = || (*format.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat;
                let is_float = tag == FLOAT || tag == LONG_FORMAT && kind() == FLOATS;
                let (mut usual, mut unit, mut shortest, mut longest) = (0, 0, 0, 0);
                client.GetSharedModeEnginePeriod(format, &mut usual, &mut unit, &mut shortest, &mut longest)?;
                if !is_float || shortest >= usual {
                    return Err(AUDCLNT_E_UNSUPPORTED_FORMAT.into());
                }
                client.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, shortest, format, None)?;
                Ok((channels.into(), rate, shortest))
            };
            let result = open();
            CoTaskMemFree(Some(format.cast()));
            result.map(|(channels, rate, period)| Self { client, channels, rate, period })
        }
    }

    /// With one channel, and with the delay that Windows usually has.
    fn open_usual(id: &str, is_raw: bool, rate: u32) -> windows::core::Result<Self> {
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let size = size_of::<f32>() as u16;
        let format = WAVEFORMATEX {
            wFormatTag: FLOAT,
            nChannels: 1,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * u32::from(size),
            nBlockAlign: size,
            wBitsPerSample: 8 * size,
            cbSize: 0,
        };
        // 50 ms, in steps of 100 ns.
        const TIME: i64 = 500_000;
        let client = Self::client(id, is_raw)?;
        unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, TIME, 0, &format, None)? };
        Ok(Self { client, channels: 1, rate, period: rate / 100 })
    }

    /// Gets everything that the microphone has heard since the last time, as one channel.
    unsafe fn read(&self, from: &IAudioCaptureClient, samples: &mut Vec<f32>) -> windows::core::Result<()> {
        samples.clear();
        unsafe {
            while from.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                from.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    samples.resize(samples.len() + count as usize, 0.0);
                } else {
                    let all = std::slice::from_raw_parts(data.cast::<f32>(), count as usize * self.channels);
                    let frames = all.chunks_exact(self.channels);
                    samples.extend(frames.map(|frame| frame.iter().sum::<f32>() / self.channels as f32));
                }
                from.ReleaseBuffer(count)?;
            }
        }
        Ok(())
    }

    /// Plays one channel on both sides.
    unsafe fn write(&self, to: &IAudioRenderClient, samples: &[f32]) -> windows::core::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let count = samples.len() as u32;
        unsafe {
            let place = to.GetBuffer(count)?.cast::<f32>();
            for (index, sample) in samples.iter().enumerate() {
                for channel in 0..self.channels {
                    // An output may have more channels, but those are not for the ears.
                    let sample = if channel < 2 { *sample } else { 0.0 };
                    place.add(index * self.channels + channel).write(sample);
                }
            }
            to.ReleaseBuffer(count, 0)
        }
    }
}
