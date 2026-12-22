//! Effects for outputs and microphones that have none of their own: the library in `effects`, which Windows loads into
//! the program that plays all sound.
//!
//! An administrator has to install it once, and to choose the devices that it is for. After that, what it does is in a
//! file for each device in `C:\ProgramData\synapse-rs`, which everybody may write. The library follows it.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, MAX_PATH};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{GUID, HSTRING, PCWSTR, w};

use crate::Result;
use crate::registry::{Key, Value};

/// What Windows calls the effects.
pub const NAME: &str = "Synapse-rs effects";
/// The classes in the library, for outputs and for microphones.
pub const SOUND: GUID = GUID::from_u128(0x65849b46_a1ef_4d47_8019_9bd7b6ed632e);
pub const MICROPHONE: GUID = GUID::from_u128(0xcc67c656_7a84_4f4a_8fa9_0d9302c85876);

const LIBRARY: &str = "synapse_rs_effects.dll";
/// What the running copy of the library is renamed to when there is a new one.
const OLD_LIBRARY: &str = "synapse_rs_effects.old";

const ENDPOINTS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio";
const CLASSES: &str = r"SOFTWARE\Classes\CLSID";
const OBJECTS: &str = r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects";
/// How things were before, for each device that has the effects.
const BEFORE: &str = r"SOFTWARE\synapse-rs\Effects";

/// The effects of a device: for each stream, for all streams together, and for the device.
const SINGLE: [&str; 3] = [
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7",
];
/// The same for lists of effects. If there is one, the single ones do not count.
const LISTS: [&str; 3] = [
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},13",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},14",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},15",
];
/// What kinds of streams each of them is for.
const MODES: [&str; 3] = [
    "{d3993a3f-99c2-4402-b5ec-a92a0367664b},5",
    "{d3993a3f-99c2-4402-b5ec-a92a0367664b},6",
    "{d3993a3f-99c2-4402-b5ec-a92a0367664b},7",
];
const USUAL_MODE: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";
const NOTHING: &str = "{00000000-0000-0000-0000-000000000000}";
/// Whether somebody switched off all effects of a device in the settings of Windows.
const SWITCHED_OFF: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";

/// How the effects are for a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The library is not on this PC.
    Missing,
    /// It is an older one than the one that came with this program.
    Outdated,
    /// It is not used for this device.
    Detached,
    /// Somebody switched off all effects of the device in Windows.
    SwitchedOff,
    Ready,
}

/// An output or a microphone in the registry.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    is_microphone: bool,
    /// In braces.
    guid: String,
}

impl Place {
    /// Finds it from the name that Windows has for it, such as `{0.0.1.00000000}.{edce0a64-...}`.
    fn of(id: &str) -> Option<Self> {
        let (flow, guid) = id.split_once("}.")?;
        let is_microphone = match flow {
            "{0.0.0.00000000" => false,
            "{0.0.1.00000000" => true,
            _ => return None,
        };
        Some(Self { is_microphone, guid: format!("{{{}}}", plain(guid)?) })
    }

    fn key(&self) -> String {
        let flow = if self.is_microphone { "Capture" } else { "Render" };
        format!(r"{ENDPOINTS}\{flow}\{}\FxProperties", self.guid)
    }

    fn class(&self) -> String {
        in_braces(if self.is_microphone { &MICROPHONE } else { &SOUND })
    }

    /// Which of the three kinds of effects it gets.
    ///
    /// An output gets it for all streams together. So streams that want no effects, such as your own voice, have none.
    fn kind(&self) -> usize {
        if self.is_microphone { 2 } else { 1 }
    }

    fn is_attached(&self) -> bool {
        let list = Key::open(&self.key()).and_then(|key| key.get(LISTS[self.kind()]));
        list.is_some_and(|list| contains(&list.as_texts(), &self.class()))
    }

    /// The values that the effects need, if things are like this now. The effects that are there stay.
    fn plan(&self, now: impl Fn(&str) -> Option<Value>) -> Vec<(&'static str, Value)> {
        let mut values = Vec::new();
        for kind in 0..SINGLE.len() {
            let list = now(LISTS[kind]);
            let mut effects =
                list.clone().or_else(|| now(SINGLE[kind])).map(|value| value.as_texts()).unwrap_or_default();
            effects.retain(|effect| effect != NOTHING);
            if kind == self.kind() && !contains(&effects, &self.class()) {
                effects.push(self.class());
            }
            let value = Value::list(&effects);
            if !effects.is_empty() && list.as_ref() != Some(&value) {
                values.push((LISTS[kind], value));
            }
        }
        let name = MODES[self.kind()];
        let mut modes = now(name).map(|value| value.as_texts()).unwrap_or_default();
        if !contains(&modes, USUAL_MODE) {
            modes.push(USUAL_MODE.into());
            values.push((name, Value::list(&modes)));
        }
        values
    }

    fn attach(&self) -> windows::core::Result<()> {
        let key = Key::open_for_change(&self.key())?;
        if self.is_attached() {
            return Ok(());
        }
        // A driver that was installed again may have left something from the last time.
        let path = format!(r"{BEFORE}\{}", self.guid);
        Key::delete(&path)?;
        let before = Key::create(&path)?;
        before.set("Microphone", &Value::number(self.is_microphone.into()))?;
        for name in SINGLE.into_iter().chain(LISTS).chain(MODES) {
            if let Some(value) = key.get(name) {
                before.set(name, &value)?;
            }
        }
        self.plan(|name| key.get(name)).iter().try_for_each(|(name, value)| key.set(name, value))
    }

    /// Makes everything as it was before, except for what somebody else changed in the meantime.
    fn detach(&self) -> windows::core::Result<()> {
        let path = format!(r"{BEFORE}\{}", self.guid);
        // Windows forgets devices that were not there for long. For those there is nothing to undo.
        if let (Some(before), Some(_)) = (Key::open(&path), Key::open(&self.key())) {
            let key = Key::open_for_change(&self.key())?;
            for (name, value) in self.plan(|name| before.get(name)) {
                let Some(now) = key.get(name) else { continue };
                if now == value {
                    match before.get(name) {
                        Some(value) => key.set(name, &value)?,
                        None => key.remove(name)?,
                    }
                } else if name != MODES[self.kind()] {
                    let mut effects = now.as_texts();
                    effects.retain(|effect| !effect.eq_ignore_ascii_case(&self.class()));
                    key.set(name, &Value::list(&effects))?;
                }
            }
        }
        Key::delete(&path)
    }
}

fn contains(list: &[String], text: &str) -> bool {
    list.iter().any(|other| other.eq_ignore_ascii_case(text))
}

fn in_braces(guid: &GUID) -> String {
    format!("{{{guid:?}}}")
}

/// A GUID in small letters and without braces, if it is one. It becomes the name of a file, so nothing else will do.
fn plain(guid: &str) -> Option<String> {
    let guid = guid.strip_prefix('{')?.strip_suffix('}')?.to_ascii_lowercase();
    let lengths: Vec<usize> = guid.split('-').map(str::len).collect();
    let is_guid = lengths == [8, 4, 4, 4, 12] && guid.bytes().all(|byte| byte == b'-' || byte.is_ascii_hexdigit());
    is_guid.then_some(guid)
}

/// A folder of Windows that is named in the environment.
fn windows_folder(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable).map_or_else(|| usual.into(), PathBuf::from)
}

/// Where the files with the settings are.
fn folder() -> PathBuf {
    windows_folder("ProgramData", r"C:\ProgramData").join("synapse-rs")
}

/// Where the library is. Only administrators may write there, because Windows trusts what it loads.
fn library_folder() -> PathBuf {
    windows_folder("ProgramFiles", r"C:\Program Files").join("synapse-rs")
}

/// Where somebody with more rights writes down why something did not work.
fn problem_file() -> PathBuf {
    folder().join("problem.txt")
}

/// The file with the settings for the device with this GUID.
pub fn file(guid: &str) -> Option<PathBuf> {
    Some(folder().join(format!("{}.toml", plain(guid)?)))
}

/// The library that came with this program.
fn own_library() -> Result<PathBuf> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    Ok(program.with_file_name(LIBRARY))
}

/// How things are for an output or a microphone, by the name that Windows has for it.
pub fn state(id: &str) -> State {
    let Some(place) = Place::of(id) else { return State::Detached };
    let class = Key::open(&format!(r"{CLASSES}\{}\InprocServer32", place.class()));
    let Ok(installed) = std::fs::read(library_folder().join(LIBRARY)) else { return State::Missing };
    if class.is_none() {
        return State::Missing;
    }
    if !place.is_attached() {
        return State::Detached;
    }
    if own_library().is_ok_and(|own| std::fs::read(own).is_ok_and(|own| own != installed)) {
        return State::Outdated;
    }
    let switch = Key::open(&place.key()).and_then(|key| key.get(SWITCHED_OFF)?.as_number());
    if switch == Some(1) { State::SwitchedOff } else { State::Ready }
}

/// Whether the library is on this PC.
pub fn is_installed() -> bool {
    library_folder().join(LIBRARY).exists()
}

/// Tells the effects of an output or a microphone what to do.
pub fn write(id: &str, settings: &impl Serialize) -> Result<()> {
    let file = Place::of(id).and_then(|place| file(&place.guid)).ok_or("Windows has a strange name for this device")?;
    let text = toml::to_string(settings).map_err(|error| error.to_string())?;
    if std::fs::read_to_string(&file).is_ok_and(|now| now == text) {
        return Ok(());
    }
    let write = || {
        std::fs::create_dir_all(folder())?;
        let new = file.with_extension("new");
        std::fs::write(&new, text)?;
        std::fs::rename(new, &file)
    };
    write().map_err(|error| format!("Could not write {}: {error}", file.display()))
}

/// Has the effects of a device do nothing any more.
pub fn forget(id: &str) {
    if let Some(file) = Place::of(id).and_then(|place| file(&place.guid)) {
        _ = std::fs::remove_file(file);
    }
}

/// What this program is started with to do the part that needs an administrator.
pub const INSTALL: &str = "--install-effects";
pub const REMOVE: &str = "--remove-effects";

/// Asks an administrator to install the effects for some devices. This waits for the answer, and until it is done.
pub fn ask_to_install(ids: &[String]) -> Result<()> {
    let ids = ids.iter().filter(|id| Place::of(id).is_some()).map(String::as_str);
    ask(&[INSTALL].into_iter().chain(ids).collect::<Vec<_>>().join(" "))
}

/// The same to remove them from this PC.
pub fn ask_to_remove() -> Result<()> {
    ask(REMOVE)
}

fn ask(arguments: &str) -> Result<()> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?.with_file_name("synapse-rs.exe");
    let (program, arguments) = (HSTRING::from(program.as_path()), HSTRING::from(arguments));
    let mut order = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut order).map_err(|error| match error.code() == ERROR_CANCELLED.to_hresult() {
            true => "Nothing changed, because Windows did not get the permission".to_owned(),
            false => format!("Could not start synapse-rs.exe: {}", error.message()),
        })?;
        let mut code = 1;
        WaitForSingleObject(order.hProcess, INFINITE);
        _ = GetExitCodeProcess(order.hProcess, &mut code);
        _ = CloseHandle(order.hProcess);
        if code == 0 {
            return Ok(());
        }
    }
    Err(std::fs::read_to_string(problem_file()).unwrap_or_else(|_| "Something went wrong".into()))
}

/// Does what [`ask_to_install`] or [`ask_to_remove`] asked for, and writes down why if it did not work.
pub fn answer(work: impl FnOnce() -> Result<()>) -> Result<()> {
    let result = work();
    match &result {
        Ok(()) => _ = std::fs::remove_file(problem_file()),
        Err(problem) => _ = std::fs::create_dir_all(folder()).and_then(|()| std::fs::write(problem_file(), problem)),
    }
    result
}

/// Installs the library for some devices, which only an administrator can do. The sound stops for a moment.
pub fn install(ids: &[&str]) -> Result<()> {
    let places: Option<Vec<Place>> = ids.iter().map(|id| Place::of(id)).collect();
    let places = places.filter(|places| !places.is_empty()).ok_or("These are no outputs or microphones")?;
    let folder = library_folder();
    let (library, old) = (folder.join(LIBRARY), folder.join(OLD_LIBRARY));
    let copy = || {
        std::fs::create_dir_all(&folder)?;
        // Windows may be using it. Then it cannot be replaced, but it can get another name.
        remove_file(&old)?;
        if library.exists() {
            std::fs::rename(&library, &old)?;
        }
        std::fs::copy(own_library().map_err(io::Error::other)?, &library)
    };
    copy().map_err(|error| format!("Could not copy {LIBRARY} to {}: {error}", folder.display()))?;
    std::fs::create_dir_all(self::folder()).map_err(|error| format!("Could not make a folder: {error}"))?;
    register(&library).map_err(|error| format!("Could not register the effects: {}", error.message()))?;
    let attached = places.iter().try_for_each(|place| {
        place.attach().map_err(|error| format!("Could not add the effects to a device: {}", error.message()))
    });
    let result = attached.and(restart_sound());
    _ = remove_file(&old);
    result
}

/// Removes everything that [`install`] did, and the settings of the effects.
pub fn remove() -> Result<()> {
    let places = Key::open(BEFORE).map(|before| before.keys()).unwrap_or_default();
    let undo = || {
        for guid in places {
            let kind = Key::open(&format!(r"{BEFORE}\{guid}")).and_then(|key| key.get("Microphone")?.as_number());
            Place { is_microphone: kind == Some(1), guid }.detach()?;
        }
        Key::delete(r"SOFTWARE\synapse-rs")?;
        for class in [&SOUND, &MICROPHONE].map(in_braces) {
            Key::delete(&format!(r"{OBJECTS}\{class}"))?;
            Key::delete(&format!(r"{CLASSES}\{class}"))?;
        }
        Ok(())
    };
    undo().map_err(|error: windows::core::Error| format!("Could not remove the effects: {}", error.message()))?;
    restart_sound()?;
    let clean = || {
        for file in [LIBRARY, OLD_LIBRARY] {
            remove_file(&library_folder().join(file))?;
        }
        // Somebody may have put something else into these.
        _ = std::fs::remove_dir(library_folder());
        for file in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
            if file.path().extension().is_some_and(|kind| kind == "toml" || kind == "new") {
                std::fs::remove_file(file.path())?;
            }
        }
        remove_file(&problem_file())?;
        _ = std::fs::remove_dir(folder());
        Ok(())
    };
    clean().map_err(|error: io::Error| format!("Could not remove the files of the effects: {error}"))
}

/// Removes a file, if there is one.
fn remove_file(file: &Path) -> io::Result<()> {
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Tells Windows what the library has.
fn register(library: &Path) -> windows::core::Result<()> {
    /// `IAudioProcessingObject`, the interface that Windows talks to it with.
    const INTERFACE: &str = "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}";
    for class in [&SOUND, &MICROPHONE].map(in_braces) {
        Key::create(&format!(r"{CLASSES}\{class}"))?.set("", &Value::text(NAME))?;
        let server = Key::create(&format!(r"{CLASSES}\{class}\InprocServer32"))?;
        server.set("", &Value::text(&library.to_string_lossy()))?;
        server.set("ThreadingModel", &Value::text("Both"))?;
        let object = Key::create(&format!(r"{OBJECTS}\{class}"))?;
        object.set("FriendlyName", &Value::text(NAME))?;
        object.set("Copyright", &Value::text(""))?;
        object.set("APOInterface0", &Value::text(INTERFACE))?;
        for (name, number) in [
            ("MajorVersion", 1),
            ("MinorVersion", 0),
            // It can work in place, and neither channels, rate nor kind of the samples can change.
            ("Flags", 15),
            ("MinInputConnections", 1),
            ("MaxInputConnections", 1),
            ("MinOutputConnections", 1),
            ("MaxOutputConnections", 1),
            ("MaxInstances", u32::MAX),
            ("NumAPOInterfaces", 1),
        ] {
            object.set(name, &Value::number(number))?;
        }
    }
    Ok(())
}

/// Restarts the part of Windows that plays sound, with everything that depends on it. It only looks for effects then.
fn restart_sound() -> Result<()> {
    use std::os::windows::process::CommandExt;
    /// It gets no window.
    const HIDDEN: u32 = 0x0800_0000;
    let mut path = [0; MAX_PATH as usize];
    let length = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    let system = PathBuf::from(String::from_utf16_lossy(&path[..length]));
    let shell = system.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let order = "$ErrorActionPreference = 'Stop'; Restart-Service -Name Audiosrv -Force";
    let result =
        Command::new(shell).args(["-NoProfile", "-NonInteractive", "-Command", order]).creation_flags(HIDDEN).output();
    match result {
        Ok(output) if output.status.success() => Ok(()),
        _ => Err("The effects are there, but the sound of Windows did not restart. Restart the PC to use them".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const OUTPUT: &str = "{0.0.0.00000000}.{DAC4F4B2-c7b6-4059-8d05-ee86865b1532}";
    const INPUT: &str = "{0.0.1.00000000}.{edce0a64-ca89-4e4b-b8bf-d0d4a666baef}";

    #[test]
    fn only_devices_have_a_file() {
        let output = Place::of(OUTPUT).unwrap();
        assert_eq!((output.is_microphone, &*output.guid), (false, "{dac4f4b2-c7b6-4059-8d05-ee86865b1532}"));
        assert!(Place::of(INPUT).unwrap().is_microphone);
        let file = file(&output.guid).unwrap();
        assert_eq!(file.file_name().unwrap(), "dac4f4b2-c7b6-4059-8d05-ee86865b1532.toml");
        for wrong in ["", "{0.0.0.00000000}.{..\\..\\x}", "{0.0.2.00000000}.{dac4f4b2-c7b6-4059-8d05-ee86865b1532}"] {
            assert_eq!(Place::of(wrong), None);
        }
        assert_eq!(super::file("{dac4f4b2-c7b6-4059-8d05-ee86865b153/}"), None);
        assert_eq!(in_braces(&SOUND), "{65849B46-A1EF-4D47-8019-9BD7B6ED632E}");
    }

    #[test]
    fn effects_that_are_there_stay() {
        let plan = |id: &str, now: &[(&'static str, Value)]| {
            let now: BTreeMap<_, _> = now.iter().cloned().collect();
            Place::of(id).unwrap().plan(|name| now.get(name).cloned()).into_iter().collect::<BTreeMap<_, _>>()
        };
        let (sound, voice) = (in_braces(&SOUND), in_braces(&MICROPHONE));
        let usual = Value::list(&[USUAL_MODE]);

        // The CX31993 has nothing but a place for it.
        let empty = [(SINGLE[0], Value::text(NOTHING)), (MODES[1], usual.clone())];
        assert_eq!(plan(OUTPUT, &empty), [(LISTS[1], Value::list(&[&sound]))].into());
        assert_eq!(plan(INPUT, &[]), [(LISTS[2], Value::list(&[&voice])), (MODES[2], usual.clone())].into());

        // With a list, single effects would not count any more. So they go into lists too.
        let single = [(SINGLE[0], Value::text("{a}")), (SINGLE[1], Value::text("{b}")), (MODES[1], usual.clone())];
        let lists = [(LISTS[0], Value::list(&["{a}"])), (LISTS[1], Value::list(&["{b}", &sound]))];
        assert_eq!(plan(OUTPUT, &single), lists.clone().into());

        // Lists only get longer, and a second time nothing happens.
        let list = [(LISTS[1], Value::list(&["{c}"])), (SINGLE[1], Value::text("{b}")), (MODES[1], usual.clone())];
        assert_eq!(plan(OUTPUT, &list), [(LISTS[1], Value::list(&["{c}", &sound]))].into());
        let [first, second] = lists;
        assert!(plan(OUTPUT, &[first, second, (MODES[1], usual)]).is_empty());
    }
}
