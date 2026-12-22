//! Windows' own window to choose a file.

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{PWSTR, w};

/// Waits until somebody chose a file, so it needs a thread of its own.
pub fn open() -> Option<String> {
    let mut path = [0; 1024];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: w!("Programs\0*.exe;*.lnk;*.bat;*.cmd\0All files\0*.*\0"),
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrTitle: w!("What to open"),
        Flags: OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    unsafe {
        // That is the window of this program, because somebody just clicked on it.
        dialog.hwndOwner = GetForegroundWindow();
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if !GetOpenFileNameW(&mut dialog).as_bool() {
            return None;
        }
    }
    let length = path.iter().position(|unit| *unit == 0)?;
    Some(String::from_utf16_lossy(&path[..length]))
}
