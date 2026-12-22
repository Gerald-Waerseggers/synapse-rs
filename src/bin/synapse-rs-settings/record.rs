//! Hears keys and clicks, wherever they go, to record them.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ptr::null_mut;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use eframe::egui;
use synapse_rs::action::Click;
use synapse_rs::keys::{Key, Keys};
use synapse_rs::macros::{Direction, Step};
use synapse_rs::{Result, input};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_NUMLOCK, VK_PAUSE, VK_RSHIFT, VK_SNAPSHOT};
use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_REMOVE, RegisterRawInputDevices};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED,
    LLKHF_UP, MSG, MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_QUIT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP, WindowFromPoint,
};

/// Something that somebody did, and where the pointer was then.
pub struct Heard {
    pub at: Instant,
    pub step: Step,
    pub place: Option<(i32, i32)>,
}

/// Hears everything for as long as it exists.
pub struct Recorder {
    pub heard: Receiver<Heard>,
    number: u32,
    thread: Option<JoinHandle<()>>,
}

/// What the functions need that Windows calls. They are always called by the thread that asked for it.
struct Ear {
    tell: Sender<Heard>,
    window: egui::Context,
    /// Whether keys only count while this window is in front.
    only_here: bool,
    /// Windows repeats keys that are held.
    held: HashSet<Key>,
}

thread_local! {
    static EAR: RefCell<Option<Ear>> = const { RefCell::new(None) };
}

impl Recorder {
    /// Keys that are pressed while this window is in front do nothing else in the meantime. The mouse is only heard
    /// outside of this window. With `only_here`, keys for other windows are left alone.
    pub fn start(window: egui::Context, only_here: bool) -> Result<Self> {
        let (tell, heard) = mpsc::channel();
        let (ready, number) = mpsc::channel();
        let thread = thread::spawn(move || {
            EAR.set(Some(Ear { tell, window, only_here, held: HashSet::new() }));
            let hooks = match hook() {
                Ok(hooks) => hooks,
                Err(error) => {
                    _ = ready.send(Err(format!("Windows does not tell the keys: {error}")));
                    return;
                }
            };
            unsafe {
                _ = ready.send(Ok(GetCurrentThreadId()));
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {}
                for hook in hooks {
                    _ = UnhookWindowsHookEx(hook);
                }
            }
        });
        let number = number.recv().map_err(|_| "Windows does not tell the keys")??;
        Ok(Self { heard, number, thread: Some(thread) })
    }
}

/// Has Windows call this thread for each key and each click.
fn hook() -> windows::core::Result<[HHOOK; 2]> {
    /// Pointers and keyboards, as USB numbers them.
    const RAW: [RAWINPUTDEVICE; 2] = {
        let usual = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_REMOVE, hwndTarget: HWND(null_mut()) };
        [usual, RAWINPUTDEVICE { usUsage: 6, ..usual }]
    };
    unsafe {
        // The library for the window asks for these. Windows then does not call the hooks of this program while its
        // window is in front, and the window has no use for them.
        _ = RegisterRawInputDevices(&RAW, size_of::<RAWINPUTDEVICE>() as u32);
        let module = Some(GetModuleHandleW(None)?.into());
        let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0)?;
        let clicks =
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0).inspect_err(|_| _ = UnhookWindowsHookEx(keys))?;
        Ok([keys, clicks])
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        _ = unsafe { PostThreadMessageW(self.number, WM_QUIT, WPARAM(0), LPARAM(0)) };
        _ = self.thread.take().map(JoinHandle::join);
    }
}

fn is_own(window: HWND) -> bool {
    let mut process = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut process));
        process == GetCurrentProcessId()
    }
}

/// Passes something on, unless it is the end of something that was not heard.
fn tell(step: Step, place: Option<(i32, i32)>) {
    EAR.with_borrow_mut(|ear| {
        let Some(ear) = ear else { return };
        let is_new = match &step {
            Step::Key(key, Direction::Down) => ear.held.insert(*key),
            Step::Key(key, Direction::Up) => ear.held.remove(key),
            _ => true,
        };
        if is_new && ear.tell.send(Heard { at: Instant::now(), step, place }).is_ok() {
            ear.window.request_repaint();
        }
    });
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let next = || unsafe { CallNextHookEx(None, code, wparam, lparam) };
    let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    if code < 0 || info.dwExtraInfo == input::OWN {
        return next();
    }
    // Windows adds a Ctrl to AltGr, which nobody pressed.
    const NOT_PRESSED: u32 = 0x21d;
    if info.scanCode == NOT_PRESSED {
        return next();
    }
    let is_here = is_own(unsafe { GetForegroundWindow() });
    if !is_here && EAR.with_borrow(|ear| ear.as_ref().is_none_or(|ear| ear.only_here)) {
        return next();
    }
    if let Some(key) = key_of(info) {
        let direction = if info.flags.contains(LLKHF_UP) { Direction::Up } else { Direction::Down };
        tell(Step::Key(key, direction), None);
    }
    // Space would press the button to stop, for example.
    if is_here { LRESULT(1) } else { next() }
}

fn key_of(info: &KBDLLHOOKSTRUCT) -> Option<Key> {
    // The scan codes of these are not those that they have elsewhere.
    match VIRTUAL_KEY(info.vkCode as u16) {
        VK_PAUSE => "Pause".parse().ok(),
        VK_NUMLOCK => "NumLock".parse().ok(),
        VK_SNAPSHOT => "PrintScreen".parse().ok(),
        VK_RSHIFT => "RShift".parse().ok(),
        _ => {
            let extended = if info.flags.contains(LLKHF_EXTENDED) { 0xe000 } else { 0 };
            Key::from_scan_code(info.scanCode as u16 | extended)
        }
    }
}

unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
    if code >= 0
        && info.dwExtraInfo != input::OWN
        && let Some(step) = click_of(wparam.0 as u32, (info.mouseData >> 16) as i16)
    {
        let POINT { x, y } = info.pt;
        if !is_own(unsafe { WindowFromPoint(info.pt) }) {
            tell(step, Some((x, y)));
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn click_of(message: u32, data: i16) -> Option<Step> {
    let side = if data == 1 { Click::Back } else { Click::Forward };
    let (click, direction) = match message {
        WM_LBUTTONDOWN => (Click::Left, Direction::Down),
        WM_LBUTTONUP => (Click::Left, Direction::Up),
        WM_RBUTTONDOWN => (Click::Right, Direction::Down),
        WM_RBUTTONUP => (Click::Right, Direction::Up),
        WM_MBUTTONDOWN => (Click::Wheel, Direction::Down),
        WM_MBUTTONUP => (Click::Wheel, Direction::Up),
        WM_XBUTTONDOWN => (side, Direction::Down),
        WM_XBUTTONUP => (side, Direction::Up),
        WM_MOUSEWHEEL if data > 0 => (Click::ScrollUp, Direction::Down),
        WM_MOUSEWHEEL => (Click::ScrollDown, Direction::Down),
        WM_MOUSEHWHEEL if data > 0 => (Click::ScrollRight, Direction::Down),
        WM_MOUSEHWHEEL => (Click::ScrollLeft, Direction::Down),
        _ => return None,
    };
    Some(Step::Click(click, direction))
}

/// Hears which keys somebody presses together.
pub struct KeyCatcher {
    recorder: Recorder,
    keys: Keys,
}

impl KeyCatcher {
    pub fn start(window: egui::Context) -> Result<Self> {
        Ok(Self { recorder: Recorder::start(window, true)?, keys: Keys::default() })
    }

    /// What was pressed so far, and whether that is all, because a key was let go. Until then the window must not get
    /// any of them.
    pub fn keys(&mut self) -> (Keys, bool) {
        for heard in self.recorder.heard.try_iter() {
            match heard.step {
                Step::Key(_, Direction::Up) => return (self.keys, self.keys != Keys::default()),
                Step::Key(key, Direction::Down) => match key.modifier() {
                    Some(bit) => self.keys.modifiers |= bit,
                    None => self.keys.key = Some(key),
                },
                _ => {}
            }
        }
        (self.keys, false)
    }
}
