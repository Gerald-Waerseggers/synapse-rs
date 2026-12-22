//! Follows the PC: sleep and shutdown, devices that come and go, and other programs in front. A hidden window hears
//! about all of these. The icon next to the clock belongs to it too.

use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows::Win32::Devices::HumanInterfaceDevice::GUID_DEVINTERFACE_HID;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Media::Audio::{DEVINTERFACE_AUDIO_CAPTURE, DEVINTERFACE_AUDIO_RENDER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::RegisterSuspendResumeNotification;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE, DBT_DEVTYP_DEVICEINTERFACE,
    DEV_BROADCAST_DEVICEINTERFACE_W, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowW, GetMessageW, GetWindowThreadProcessId, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PBT_APMSUSPEND, PostMessageW, PostQuitMessage, RegisterClassW, RegisterDeviceNotificationW, RegisterWindowMessageW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_DEVICECHANGE, WM_ENDSESSION, WM_POWERBROADCAST,
    WNDCLASSW,
};
use windows::core::{Owned, PCWSTR, w};

use crate::crew::{Crew, Event};
use crate::status::Board;
use crate::{Result, foreground, tray};

const WINDOW_CLASS: PCWSTR = w!("synapse-rs");

/// Windows waits about 2 seconds before it goes to sleep, and 5 before it ends a program at shutdown.
const SLEEP_PATIENCE: Duration = Duration::from_millis(1800);
const STOP_PATIENCE: Duration = Duration::from_millis(4500);

/// Says that somebody wrote something on the board.
const REFRESH: u32 = WM_APP + 1;

/// What the window needs. Windows calls it without a way to hand it something.
struct Host {
    crew: Arc<Crew>,
    board: Arc<Board>,
    settings: Option<PathBuf>,
    /// The message that says that there is a new taskbar, which knows nothing of the icon.
    new_taskbar: u32,
}

static HOST: OnceLock<Host> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Follows the PC and the user until it is time to stop.
pub fn run(crew: Arc<Crew>, board: Arc<Board>, settings: Option<PathBuf>) -> Result<()> {
    let run = || unsafe {
        let new_taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        _ = HOST.set(Host { crew, board, settings, new_taskbar });

        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: instance,
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let (no_style, plain) = (WINDOW_EX_STYLE::default(), WINDOW_STYLE::default());
        let window =
            CreateWindowExW(no_style, WINDOW_CLASS, WINDOW_CLASS, plain, 0, 0, 0, 0, None, None, Some(instance), None)?;
        WINDOW.store(window.0 as isize, Ordering::SeqCst);
        // PCs with modern standby only announce sleep to windows that ask for it.
        _ = RegisterSuspendResumeNotification(window.into(), DEVICE_NOTIFY_WINDOW_HANDLE);
        for kind in [GUID_DEVINTERFACE_HID, DEVINTERFACE_AUDIO_RENDER, DEVINTERFACE_AUDIO_CAPTURE] {
            let devices = DEV_BROADCAST_DEVICEINTERFACE_W {
                dbcc_size: size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32,
                dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE.0,
                dbcc_classguid: kind,
                ..Default::default()
            };
            _ = RegisterDeviceNotificationW(window.into(), (&raw const devices).cast(), DEVICE_NOTIFY_WINDOW_HANDLE);
        }
        foreground::watch();
        note_program(foreground::program());
        tray::show(window);
        refresh();

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
        Ok::<_, windows::core::Error>(())
    };
    run().map_err(|error| format!("Could not start: {error}"))
}

/// Has the icon show what is on the board now.
pub fn refresh() {
    let window = HWND(WINDOW.load(Ordering::SeqCst) as *mut _);
    if !window.is_invalid() {
        _ = unsafe { PostMessageW(Some(window), REFRESH, WPARAM(0), LPARAM(0)) };
    }
}

pub fn note_program(program: String) {
    // The menu of the icon needs a window in front as well.
    if let Some(host) = HOST.get().filter(|_| !program.is_empty() && program != "synapse-rs.exe") {
        host.crew.tell(&Event::Program(program));
    }
}

unsafe extern "system" fn window_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(host) = HOST.get() else { return unsafe { DefWindowProcW(window, message, wparam, lparam) } };
    match message {
        WM_POWERBROADCAST => {
            match wparam.0 as u32 {
                PBT_APMSUSPEND => host.crew.announce(Event::Sleep, SLEEP_PATIENCE),
                // The second one comes only when a person woke the PC.
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => host.crew.tell(&Event::Wake),
                _ => {}
            }
            return LRESULT(1);
        }
        WM_DEVICECHANGE => {
            if [DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE].contains(&(wparam.0 as u32)) {
                host.crew.tell(&Event::Devices);
            }
            return LRESULT(1);
        }
        // The PC shuts down or the user signs out. Windows ends the program once this returns.
        WM_ENDSESSION if wparam.0 != 0 => host.crew.announce(Event::Stop, STOP_PATIENCE),
        WM_CLOSE => {
            host.crew.announce(Event::Stop, STOP_PATIENCE);
            _ = unsafe { DestroyWindow(window) };
        }
        WM_DESTROY => {
            WINDOW.store(0, Ordering::SeqCst);
            tray::hide(window);
            unsafe { PostQuitMessage(0) };
        }
        REFRESH => tray::refresh(window, &host.board.read()),
        tray::MESSAGE => tray::react(window, lparam, host.settings.as_deref(), &host.board.read()),
        _ if message == host.new_taskbar => {
            tray::show(window);
            refresh();
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// The copy of this program that is running, if there is one.
pub struct Running(HWND);

impl Running {
    pub fn find() -> Option<Self> {
        unsafe { FindWindowW(WINDOW_CLASS, None) }.ok().map(Self)
    }

    /// Asks it to stop, and returns whether it has.
    pub fn stop(&self) -> bool {
        unsafe {
            let mut id = 0;
            GetWindowThreadProcessId(self.0, Some(&mut id));
            let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, id) else { return false };
            let process = Owned::new(process);
            _ = PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0));
            WaitForSingleObject(*process, 2 * STOP_PATIENCE.as_millis() as u32) == WAIT_OBJECT_0
        }
    }
}

/// The date and time, for the log.
pub fn local_time() -> String {
    let time = unsafe { GetLocalTime() };
    let (date, clock) = ((time.wYear, time.wMonth, time.wDay), (time.wHour, time.wMinute, time.wSecond));
    format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", date.0, date.1, date.2, clock.0, clock.1, clock.2)
}
