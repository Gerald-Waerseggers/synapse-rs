//! Tells which program is in use, for the profiles that belong to one.

use std::path::Path;

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, EnumWindows, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsWindowVisible, WINEVENT_OUTOFCONTEXT, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, Owned, PWSTR};

use crate::lifecycle;

/// Has Windows tell when another window comes to the front. It does that to the thread that asks, which needs to handle
/// messages.
pub fn watch() {
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
}

unsafe extern "system" fn changed(_: HWINEVENTHOOK, _: u32, window: HWND, _: i32, _: i32, _: u32, _: u32) {
    lifecycle::note_program(program_of(window));
}

/// The name of the file of the program in front, such as `game.exe`. It is empty when Windows does not tell.
pub fn program() -> String {
    program_of(unsafe { GetForegroundWindow() })
}

/// The programs that have a window now, for a list to choose from.
pub fn programs() -> Vec<String> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        unsafe {
            let mut is_hidden = 0u32;
            _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut is_hidden).cast(), size_of::<u32>() as u32);
            let is_tool = GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize != 0;
            if IsWindowVisible(window).as_bool() && is_hidden == 0 && !is_tool && GetWindowTextLengthW(window) > 0 {
                (*(list.0 as *mut Vec<String>)).push(program_of(window));
            }
        }
        BOOL(1)
    }
    let mut programs: Vec<String> = Vec::new();
    _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut programs as isize)) };
    programs.sort_by_key(|program| program.to_lowercase());
    programs.dedup_by(|one, other| one.eq_ignore_ascii_case(other));
    programs.retain(|program| !program.is_empty());
    programs
}

fn program_of(window: HWND) -> String {
    let mut path = [0; 1024];
    let mut length = path.len() as u32;
    let find = |path: &mut [u16], length: &mut u32| unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id)?);
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), length)
    };
    if find(&mut path, &mut length).is_err() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&path[..length as usize]);
    Path::new(&path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}
