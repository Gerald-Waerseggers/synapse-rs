//! The icon next to the clock. A click opens the settings window, and a right click a menu with the profiles.

use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics, HMENU, IMAGE_ICON, LR_DEFAULTCOLOR,
    LoadImageW, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXSMICON, SM_CYSMICON,
    SetForegroundWindow, SetMenuDefaultItem, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP,
    WM_CLOSE, WM_CONTEXTMENU,
};
use windows::core::{HSTRING, PCWSTR};

use crate::devices::{HEADSETS, MICE};
use crate::log;
use crate::settings::{Profile, Settings};
use crate::status::Status;

/// What the icon sends to its window.
pub const MESSAGE: u32 = WM_APP;
/// `NIN_KEYSELECT`: the icon was chosen with the keyboard.
const KEY_SELECT: u32 = NIN_SELECT | 1;

pub fn show(window: HWND) {
    unsafe {
        let size = [SM_CXSMICON, SM_CYSMICON].map(|side| GetSystemMetrics(side));
        let module = GetModuleHandleW(None).ok().map(Into::into);
        // It is the program's own icon, see build.rs.
        let icon = LoadImageW(module, PCWSTR(1 as _), IMAGE_ICON, size[0], size[1], LR_DEFAULTCOLOR);
        let mut data = data(window);
        data.uFlags = NIF_MESSAGE | NIF_ICON;
        data.uCallbackMessage = MESSAGE;
        data.hIcon = windows::Win32::UI::WindowsAndMessaging::HICON(icon.unwrap_or_default().0);
        // Without a taskbar this fails, and once there is one it says so.
        _ = Shell_NotifyIconW(NIM_ADD, &data);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

pub fn hide(window: HWND) {
    _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(window)) };
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() }
}

/// Copies a text into a field, whose last letter stays zero.
fn put(text: &str, field: &mut [u16]) {
    let last = field.len() - 1;
    for (to, from) in field[..last].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

/// Shows how the devices are when somebody points at the icon, and says once when a battery is low.
pub fn refresh(window: HWND, status: &Status) {
    static WARNED: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let mut data = data(window);
    data.uFlags = NIF_TIP | NIF_SHOWTIP;
    put(&describe(status), &mut data.szTip);
    _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };

    let mut warned = WARNED.lock().unwrap_or_else(|broken| broken.into_inner());
    for model in MICE {
        let Some(level) = status.mice.get(model.id).filter(|mouse| mouse.is_low).and_then(|mouse| mouse.battery) else {
            warned.retain(|id| *id != model.id);
            continue;
        };
        if !warned.contains(&model.id) {
            warned.push(model.id);
            data.uFlags = NIF_INFO;
            data.dwInfoFlags = NIIF_WARNING;
            put(&format!("{}: battery low", model.name), &mut data.szInfoTitle);
            put(&format!("{level} % is left."), &mut data.szInfo);
            _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        }
    }
}

fn describe(status: &Status) -> String {
    let mut lines = Vec::new();
    for model in MICE {
        if let Some(mouse) = status.mice.get(model.id) {
            let battery = mouse.battery.map(|level| format!(": {level} %")).unwrap_or_default();
            lines.push(format!("{}{battery}", model.name));
        }
    }
    for model in HEADSETS {
        if let Some(headset) = status.headsets.get(model.id) {
            let mode = if headset.mode.is_empty() { "" } else { &format!(": {}", crate::thx::label(&headset.mode)) };
            lines.push(format!("{}{mode}", model.name));
        }
    }
    for (id, headset) in &status.headsets {
        if !HEADSETS.iter().any(|model| model.id == id) {
            let mode = if headset.mode.is_empty() { "" } else { &format!(": {}", headset.mode) };
            lines.push(format!("{}{mode}", headset.name));
        }
    }
    if lines.is_empty() { "No device".into() } else { lines.join("\n") }
}

/// Reacts to what somebody does with the icon.
pub fn react(window: HWND, lparam: LPARAM, settings: Option<&Path>, status: &Status) {
    match lparam.0 as u32 & 0xffff {
        NIN_SELECT | KEY_SELECT => open_settings(settings),
        WM_CONTEXTMENU => match menu(window, settings, status) {
            Some(Choice::Open) => open_settings(settings),
            Some(Choice::Quit) => {
                _ = unsafe { PostMessageW(Some(window), WM_CLOSE, Default::default(), Default::default()) };
            }
            Some(Choice::MouseProfile(id, name)) => change(settings, |settings| {
                settings.mice.entry(id.into()).or_default().profile = name;
            }),
            Some(Choice::HeadsetProfile(id, name)) => change(settings, |settings| {
                settings.headsets.entry(id).or_default().profile = name;
            }),
            Some(Choice::Surround(id)) => change(settings, |settings| {
                let headset = settings.headsets.entry(id).or_default();
                for profile in headset.profiles.iter_mut().filter(|profile| profile.name == headset.profile) {
                    profile.surround.on = !profile.surround.on;
                }
            }),
            None => {}
        },
        _ => {}
    }
}

enum Choice {
    Open,
    MouseProfile(&'static str, String),
    HeadsetProfile(String, String),
    Surround(String),
    Quit,
}

/// Shows the menu and returns what was chosen.
fn menu(window: HWND, path: Option<&Path>, status: &Status) -> Option<Choice> {
    let settings = path.and_then(|path| Settings::load(path).ok().flatten()).unwrap_or_else(Settings::first);
    let mut choices = Vec::new();
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut add = |label: &str, is_checked: bool, choice: Choice| {
            choices.push(choice);
            let flags = if is_checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            // They count from 1, because 0 means that nothing was chosen.
            _ = AppendMenuW(menu, flags, choices.len(), &HSTRING::from(label));
        };
        let line = |menu: HMENU| _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let title = |menu: HMENU, name: &str| {
            line(menu);
            _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(name));
        };
        add("Settings", false, Choice::Open);
        _ = SetMenuDefaultItem(menu, 1, 0);
        for model in MICE.iter().filter(|model| status.mice.contains_key(model.id)) {
            title(menu, model.name);
            let mut mouse = settings.mouse(model);
            for profile in &mut mouse.profiles {
                let name = profile.name().clone();
                add(&name, name == mouse.profile, Choice::MouseProfile(model.id, name.clone()));
            }
        }
        for (id, own) in &status.headsets {
            let model = HEADSETS.iter().find(|model| model.id == id);
            title(menu, model.map_or(&own.name, |model| model.name));
            let mut headset = settings.headsets.get(id).cloned().unwrap_or_default();
            for profile in &mut headset.profiles {
                let name = profile.name().clone();
                add(&name, name == headset.profile, Choice::HeadsetProfile(id.clone(), name.clone()));
            }
            let is_on = headset.profiles.iter().any(|one| one.name == headset.profile && one.surround.on);
            line(menu);
            add("Surround sound", is_on, Choice::Surround(id.clone()));
        }
        line(menu);
        add("Quit", false, Choice::Quit);

        // Without this the menu stays open when somebody clicks elsewhere.
        _ = SetForegroundWindow(window);
        let mut at = POINT::default();
        _ = GetCursorPos(&mut at);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, at.x, at.y, None, window, None);
        _ = DestroyMenu(menu);
        let index = (chosen.0 as usize).checked_sub(1)?;
        choices.into_iter().nth(index)
    }
}

/// Everybody follows the file, so this is all there is to do.
fn change(path: Option<&Path>, change: impl FnOnce(&mut Settings)) {
    if let Some(Err(problem)) = path.map(|path| Settings::change(path, change)) {
        log(&problem);
    }
}

fn open_settings(settings: Option<&Path>) {
    let Ok(program) = std::env::current_exe() else { return };
    let mut window = Command::new(program.with_file_name("synapse-rs-settings.exe"));
    if let Some(settings) = settings {
        window.arg("--settings").arg(settings);
    }
    if let Err(error) = window.spawn() {
        log(&format!("Could not open the settings window: {error}"));
    }
}
