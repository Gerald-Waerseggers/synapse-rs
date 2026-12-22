//! Presses keys and mouse buttons for the user.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_NUMLOCK, VK_PAUSE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WHEEL_DELTA,
    XBUTTON1, XBUTTON2,
};

use crate::action::Click;
use crate::keys::{Key, Keys};

/// Marks what this program sends, so that it does not record itself.
pub const OWN: usize = 0x5359_4e52;

fn send(inputs: &[INPUT]) {
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
}

fn keyboard(key: VIRTUAL_KEY, code: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: key, wScan: code, dwFlags: flags, time: 0, dwExtraInfo: OWN };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32, x: i32, y: i32) -> INPUT {
    let mi = MOUSEINPUT { dx: x, dy: y, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: OWN };
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }
}

pub fn key(key: Key, down: bool) {
    let up = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    let input = match key.name() {
        // The scan codes of these two are the same but for the way in which a keyboard sends them.
        "Pause" => keyboard(VK_PAUSE, 0, up),
        "NumLock" => keyboard(VK_NUMLOCK, 0x45, up | KEYEVENTF_EXTENDEDKEY),
        // Games go by the scan code.
        _ => {
            let code = key.scan_code();
            let extended = if code > 0xff { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
            keyboard(VIRTUAL_KEY(0), code & 0xff, up | extended | KEYEVENTF_SCANCODE)
        }
    };
    send(&[input]);
}

/// Presses keys together and lets them go.
pub fn tap(keys: Keys) {
    let keys: Vec<Key> = keys.each().collect();
    keys.iter().for_each(|one| key(*one, true));
    keys.iter().rev().for_each(|one| key(*one, false));
}

pub fn click(button: Click, down: bool) {
    let side = |data: u16| (if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, i32::from(data));
    let step = WHEEL_DELTA as i32;
    let (flags, data) = match button {
        Click::Left if down => (MOUSEEVENTF_LEFTDOWN, 0),
        Click::Left => (MOUSEEVENTF_LEFTUP, 0),
        Click::Right if down => (MOUSEEVENTF_RIGHTDOWN, 0),
        Click::Right => (MOUSEEVENTF_RIGHTUP, 0),
        Click::Wheel if down => (MOUSEEVENTF_MIDDLEDOWN, 0),
        Click::Wheel => (MOUSEEVENTF_MIDDLEUP, 0),
        Click::Back => side(XBUTTON1),
        Click::Forward => side(XBUTTON2),
        // The rest happens when the button goes down.
        _ if !down => return,
        Click::ScrollUp => (MOUSEEVENTF_WHEEL, step),
        Click::ScrollDown => (MOUSEEVENTF_WHEEL, -step),
        Click::ScrollLeft => (MOUSEEVENTF_HWHEEL, -step),
        Click::ScrollRight => (MOUSEEVENTF_HWHEEL, step),
        Click::Double => {
            let both = [mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0), mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0)];
            return send(&[both, both].concat());
        }
    };
    send(&[mouse(flags, data, 0, 0)]);
}

/// Moves the pointer to a place on the screens, in pixels from the corner of the main one.
pub fn move_to(x: i32, y: i32) {
    let [left, top, width, height] = [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN]
        .map(|what| unsafe { GetSystemMetrics(what) });
    // Windows wants it in parts of all screens together.
    let part = |at: i32, size: i32| (at * 0x10000 + 0x8000) / size.max(1);
    let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send(&[mouse(flags, 0, part(x - left, width), part(y - top, height))]);
}

/// Types a text, whatever keyboard is in use.
pub fn text(text: &str) {
    for letter in text.replace("\r\n", "\n").encode_utf16() {
        let (key, code, flags) = match letter {
            10 => (VK_RETURN, 0x1c, KEYBD_EVENT_FLAGS(0)),
            _ => (VIRTUAL_KEY(0), letter, KEYEVENTF_UNICODE),
        };
        send(&[keyboard(key, code, flags), keyboard(key, code, flags | KEYEVENTF_KEYUP)]);
    }
}
