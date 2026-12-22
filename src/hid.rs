//! The way to the devices. To Windows each of them is a few input devices (HID), which take and send reports.

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    GUID_DEVINTERFACE_HID, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetFeature,
    HidD_GetPreparsedData, HidD_SetFeature, HidP_GetCaps, HidP_GetUsages, HidP_Input, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::IO::CancelSynchronousIo;

use crate::Result;

/// The input devices with these numbers that are there now, as files that can be opened. `part` says which of the
/// device's several ones, such as `mi_01&col04`.
pub fn find(vendor: u16, product: u16, part: &str) -> Vec<String> {
    let device = format!("vid_{vendor:04x}&pid_{product:04x}&{part}#");
    all().into_iter().filter(|path| path.to_lowercase().contains(&device)).collect()
}

/// All input devices that are there now.
pub fn all() -> Vec<String> {
    let mut list = Vec::new();
    unsafe {
        let mut size = 0;
        let present = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
        if CM_Get_Device_Interface_List_SizeW(&mut size, &GUID_DEVINTERFACE_HID, None, present) != CR_SUCCESS {
            return Vec::new();
        }
        list.resize(size as usize, 0);
        if CM_Get_Device_Interface_ListW(&GUID_DEVINTERFACE_HID, None, &mut list, present) != CR_SUCCESS {
            return Vec::new();
        }
    }
    list.split(|unit| *unit == 0).filter(|path| !path.is_empty()).map(String::from_utf16_lossy).collect()
}

/// What to open a device for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Only for [`set_feature`] and [`get_feature`]. Windows allows nothing else with a mouse or a keyboard.
    Features,
    Read,
    Write,
}

pub fn open(path: &str, access: Access) -> Result<File> {
    let mut options = OpenOptions::new();
    match access {
        Access::Features => options.access_mode(0),
        Access::Read => options.read(true),
        Access::Write => options.write(true),
    };
    options.open(path).map_err(|error| format!("Could not open the device: {error}"))
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

/// Sends a feature report. Its first byte is its number.
pub fn set_feature(device: &File, report: &[u8]) -> bool {
    unsafe { HidD_SetFeature(handle(device), report.as_ptr().cast::<c_void>(), report.len() as u32) }
}

/// Fetches the feature report with the number in the first byte.
pub fn get_feature(device: &File, report: &mut [u8]) -> bool {
    unsafe { HidD_GetFeature(handle(device), report.as_mut_ptr().cast::<c_void>(), report.len() as u32) }
}

/// How a device's reports are made up.
pub struct Layout {
    data: PHIDP_PREPARSED_DATA,
    pub input_size: usize,
    pub output_size: usize,
    pub feature_size: usize,
    /// What it is for, by the numbers that USB has for that.
    pub page: u16,
    pub usage: u16,
}

// It is a piece of memory that nobody changes.
unsafe impl Send for Layout {}

impl Layout {
    pub fn of(device: &File) -> Option<Self> {
        let mut data = PHIDP_PREPARSED_DATA::default();
        let mut caps = HIDP_CAPS::default();
        unsafe {
            if !HidD_GetPreparsedData(handle(device), &mut data) {
                return None;
            }
            let known = HidP_GetCaps(data, &mut caps) == HIDP_STATUS_SUCCESS;
            let layout = Self {
                data,
                input_size: caps.InputReportByteLength.into(),
                output_size: caps.OutputReportByteLength.into(),
                feature_size: caps.FeatureReportByteLength.into(),
                page: caps.UsagePage,
                usage: caps.Usage,
            };
            known.then_some(layout)
        }
    }

    /// The numbers of the buttons that a report says are pressed.
    pub fn pressed(&self, report: &[u8]) -> Vec<u16> {
        let mut report = report.to_vec();
        let (mut buttons, mut count) = ([0; 32], 32);
        let result = unsafe {
            HidP_GetUsages(HidP_Input, self.page, None, buttons.as_mut_ptr(), &mut count, self.data, &mut report)
        };
        let count = if result == HIDP_STATUS_SUCCESS { count as usize } else { 0 };
        buttons[..count].iter().copied().filter(|button| *button != 0).collect()
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        _ = unsafe { HidD_FreePreparsedData(self.data) };
    }
}

/// Listens to a device from a thread of its own, until it is unplugged or this is dropped.
pub struct Listener(Option<JoinHandle<()>>);

impl Listener {
    /// Passes on each report. The last call, without one, says that the device is gone.
    pub fn start(path: &str, mut tell: impl FnMut(&Layout, Option<&[u8]>) + Send + 'static) -> Result<Self> {
        let mut device = open(path, Access::Read)?;
        let layout = Layout::of(&device).ok_or("Windows does not know this device's reports")?;
        let thread = thread::spawn(move || {
            // Windows fills a larger one with more than one report.
            let mut report = vec![0; layout.input_size];
            while let Ok(size) = device.read(&mut report)
                && size > 0
            {
                tell(&layout, Some(&report[..size]));
            }
            tell(&layout, None);
        });
        Ok(Self(Some(thread)))
    }

    pub fn is_running(&self) -> bool {
        self.0.as_ref().is_some_and(|thread| !thread.is_finished())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(thread) = self.0.take() {
            stop_reading(thread);
        }
    }
}

/// Ends a thread that waits for a device, which may never send anything again.
pub fn stop_reading(thread: JoinHandle<()>) {
    let deadline = Instant::now() + Duration::from_secs(1);
    while !thread.is_finished() && Instant::now() < deadline {
        _ = unsafe { CancelSynchronousIo(HANDLE(thread.as_raw_handle())) };
        thread::sleep(Duration::from_millis(1));
    }
}
