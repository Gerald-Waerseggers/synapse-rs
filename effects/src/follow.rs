//! Follows the file with the settings, on a thread of its own, for as long as there is sound.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use synapse_rs::settings::Watch;
use windows::Win32::Foundation::{HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::{HSTRING, Owned};

/// How long to wait before looking again for a folder that is not there, in milliseconds.
const NO_FOLDER: u32 = 2000;
/// No file with settings is nearly as long as this.
const LONGEST: u64 = 64 * 1024;

pub struct Follower {
    stop: Owned<HANDLE>,
    thread: Option<JoinHandle<()>>,
}

impl Follower {
    /// Passes on what is in the file, now and each time it changes, or nothing while there is none.
    pub fn start(file: PathBuf, mut tell: impl FnMut(Option<&str>) + Send + 'static) -> windows::core::Result<Self> {
        let stop = unsafe { Owned::new(CreateEventW(None, true, false, None)?) };
        let signal = Signal(*stop);
        // This comes before the first look at the file, so that no change is missed.
        let mut watch = Watch::new(file.clone());
        watch.changed();
        tell(read(&file).as_deref());
        let work = move || {
            let folder = file.parent().unwrap_or(&file);
            let mut changes = None;
            while signal.wait(folder, &mut changes) {
                if watch.changed() {
                    tell(read(&file).as_deref());
                }
            }
        };
        let thread = thread::Builder::new().spawn(work)?;
        Ok(Self { stop, thread: Some(thread) })
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        _ = unsafe { SetEvent(*self.stop) };
        self.thread.take().map(JoinHandle::join);
    }
}

fn read(file: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(file).ok()?.take(LONGEST).read_to_string(&mut text).ok()?;
    Some(text)
}

/// Says that it is time to stop.
struct Signal(HANDLE);

// The handle can be used from every thread, and exists for longer than this one.
unsafe impl Send for Signal {}

impl Signal {
    /// Waits until something in the folder may have changed. Returns whether to go on.
    fn wait(&self, folder: &Path, changes: &mut Option<Changes>) -> bool {
        unsafe {
            let Some(Changes(change)) = changes else {
                *changes = Changes::of(folder);
                // Something may have changed before anybody watched, so there is no need to wait.
                let patience = if changes.is_some() { 0 } else { NO_FOLDER };
                return WaitForSingleObject(self.0, patience) != WAIT_OBJECT_0;
            };
            let result = WaitForMultipleObjects(&[self.0, *change], false, INFINITE);
            if result == WAIT_OBJECT_0 || result == WAIT_FAILED {
                return false;
            }
            // Without the folder this fails, and later it may come back.
            if FindNextChangeNotification(*change).is_err() || !folder.exists() {
                *changes = None;
            }
            true
        }
    }
}

/// What Windows tells about the files in a folder.
struct Changes(HANDLE);

impl Changes {
    fn of(folder: &Path) -> Option<Self> {
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
        unsafe { FindFirstChangeNotificationW(&HSTRING::from(folder), false, what) }.ok().map(Self)
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        _ = unsafe { FindCloseChangeNotification(self.0) };
    }
}
