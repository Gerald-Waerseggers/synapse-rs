//! Plays the microphone in the headphones with all its effects, so that you hear yourself as others do.
//!
//! THX has a switch for this too. But that does nothing unless some program uses the microphone, and it plays on the
//! output that Windows has for calls, which may belong to another device.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDCLNT_STREAMOPTIONS_RAW, AudioCategory_Other, AudioClientProperties, IAudioCaptureClient, IAudioClient2,
    IAudioRenderClient, WAVEFORMATEX,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Error, Owned};

use crate::{Result, audio};

/// Samples in a second, from one channel. Windows converts them to what the devices use.
const RATE: u32 = 48_000;
/// A sample is an `f32`.
const FLOAT: u16 = 3;
/// How many samples may wait to be played. If there are more, the voice would come too late.
const LONGEST: u32 = RATE / 20;
/// How much silence comes first, so that there is no gap when the next samples take a little longer.
const SILENCE: u32 = RATE / 50;

/// A microphone that is played, for as long as this exists.
pub struct Hearing {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl Hearing {
    /// Plays a microphone on an output. Both are named as Windows does.
    pub fn start(microphone: &str, output: &str) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (started, wait) = mpsc::channel();
        let (microphone, output, end) = (microphone.to_owned(), output.to_owned(), stop.clone());
        let thread = thread::spawn(move || play(&microphone, &output, &end, &started).map_err(|error| problem(&error)));
        let hearing = Self { stop, thread: Some(thread) };
        // If it could not start, there is nothing to wait for.
        if wait.recv().is_ok() { Ok(hearing) } else { hearing.end().and(Err("The microphone cannot be played".into())) }
    }

    /// Whether it ended by itself, for example because the headset was unplugged.
    pub fn is_over(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Ends it, and says whether something went wrong before.
    pub fn end(mut self) -> Result<()> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().and_then(|thread| thread.join().ok()).unwrap_or(Ok(()))
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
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

fn play(microphone: &str, output: &str, stop: &AtomicBool, started: &Sender<()>) -> windows::core::Result<()> {
    let input = open(microphone, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, false)?;
    // The equalizer and the surround sound are not for your own voice. Not every output can leave them out.
    let output = open(output, 0, true).or_else(|_| open(output, 0, false))?;
    unsafe {
        let new = Owned::new(CreateEventW(None, false, false, None)?);
        input.SetEventHandle(*new)?;
        let (from, to): (IAudioCaptureClient, IAudioRenderClient) = (input.GetService()?, output.GetService()?);
        input.Start()?;
        output.Start()?;
        _ = started.send(());
        let mut samples = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            // There are new ones every 10 ms.
            WaitForSingleObject(*new, 200);
            read(&from, &mut samples)?;
            let mut waiting = output.GetCurrentPadding()?;
            if waiting == 0 {
                _ = to.GetBuffer(SILENCE)?;
                to.ReleaseBuffer(SILENCE, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
                waiting = SILENCE;
            }
            // No two devices have exactly the same speed, so now and then there are too many.
            let room = LONGEST.saturating_sub(waiting) as usize;
            let fresh = &samples[samples.len().saturating_sub(room)..];
            if !fresh.is_empty() {
                let count = fresh.len() as u32;
                to.GetBuffer(count)?.cast::<f32>().copy_from_nonoverlapping(fresh.as_ptr(), fresh.len());
                to.ReleaseBuffer(count, 0)?;
            }
        }
    }
    Ok(())
}

/// Opens a microphone or an output, on request without the effects that it has in Windows.
fn open(id: &str, flags: u32, is_raw: bool) -> windows::core::Result<IAudioClient2> {
    let flags = flags | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let size = size_of::<f32>() as u16;
    let format = WAVEFORMATEX {
        wFormatTag: FLOAT,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * u32::from(size),
        nBlockAlign: size,
        wBitsPerSample: 8 * size,
        cbSize: 0,
    };
    // In steps of 100 ns.
    let time = i64::from(LONGEST) * 10_000_000 / i64::from(RATE);
    unsafe {
        let client: IAudioClient2 = audio::device(id)?.Activate(CLSCTX_ALL, None)?;
        if is_raw {
            client.SetClientProperties(&AudioClientProperties {
                cbSize: size_of::<AudioClientProperties>() as u32,
                bIsOffload: false.into(),
                eCategory: AudioCategory_Other,
                Options: AUDCLNT_STREAMOPTIONS_RAW,
            })?;
        }
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, time, 0, &format, None)?;
        Ok(client)
    }
}

/// Gets everything that the microphone has heard since the last time.
unsafe fn read(from: &IAudioCaptureClient, samples: &mut Vec<f32>) -> windows::core::Result<()> {
    samples.clear();
    unsafe {
        while from.GetNextPacketSize()? > 0 {
            let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
            from.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                samples.resize(samples.len() + count as usize, 0.0);
            } else {
                samples.extend_from_slice(std::slice::from_raw_parts(data.cast(), count as usize));
            }
            from.ReleaseBuffer(count)?;
        }
    }
    Ok(())
}
