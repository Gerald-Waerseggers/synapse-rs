//! Looks after the Razer devices and other headsets until it is told to stop. See README.md.

// It has no window, and a terminal that starts it does not wait for it.
#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, mpsc};
use std::thread;

use synapse_rs::crew::{Crew, Event};
use synapse_rs::devices::{HEADSETS, MICE};
use synapse_rs::host::Host;
use synapse_rs::lifecycle::{self, Running};
use synapse_rs::settings::{self, Settings, Source};
use synapse_rs::status::Board;
use synapse_rs::{combo, effects, headset, log, mouse, synapse};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    // Another copy of this program asked an administrator for these, and may go on running.
    let answer = match arguments.as_slice() {
        [effects::INSTALL, devices @ ..] => Some(effects::answer(|| effects::install(devices))),
        [effects::REMOVE] => Some(effects::answer(effects::remove)),
        _ => None,
    };
    match answer {
        Some(Ok(())) => return ExitCode::SUCCESS,
        Some(Err(problem)) => {
            tell(&problem);
            return ExitCode::FAILURE;
        }
        None => {}
    }
    let problem = match (arguments.as_slice(), Running::find()) {
        ([], None) => return run(settings::default_path()),
        (["--settings", file], None) => return run(Some(file.into())),
        ([] | ["--settings", _], Some(_)) => "It is already running. Use --stop to stop it.",
        (["--stop"], None) => return ExitCode::SUCCESS,
        (["--stop"], Some(running)) if running.stop() => return ExitCode::SUCCESS,
        (["--stop"], Some(_)) => "The running copy did not stop.",
        _ => "Usage: synapse-rs [--settings FILE | --stop | --install-effects DEVICE... | --remove-effects]",
    };
    tell(problem);
    ExitCode::FAILURE
}

/// Shows a line in the terminal that started the program, if there is one.
fn tell(line: &str) {
    _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    eprintln!("{line}");
}

fn run(file: Option<PathBuf>) -> ExitCode {
    log("starting");
    if synapse::is_running() {
        log("Synapse is running too, and changes the same devices");
    }
    // Without this Windows would enlarge the menu of the icon like a picture.
    _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let mut source = file.clone().map(Source::new);
    let settings = match source.as_mut().and_then(Source::changed) {
        Some(Ok(settings)) => settings,
        Some(Err(problem)) => {
            log(&format!("{problem}. The devices stay as they are."));
            Settings::default()
        }
        None => Settings::default(),
    };
    let settings = Arc::new(settings);
    let board = Arc::new(Board::new(file.as_deref()));

    let mut crew = Crew::default();
    let (host, notes) = mpsc::channel();
    crew.add(host.clone());
    let worker = Host::new(notes, settings.clone(), file.clone());
    thread::spawn(move || worker.run());
    for model in MICE {
        let (sender, notes) = mpsc::channel();
        crew.add(sender.clone());
        let keeper = mouse::Keeper::new(model, (sender, notes), host.clone(), board.clone(), settings.clone());
        thread::spawn(move || keeper.run());
    }
    for model in HEADSETS {
        let (sender, events) = mpsc::channel();
        crew.add(sender);
        let keeper = headset::Keeper::new(model, events, board.clone(), settings.clone());
        thread::spawn(move || keeper.run());
    }
    let (sender, events) = mpsc::channel();
    crew.add(sender);
    let keeper = combo::Keeper::new(events, board.clone(), settings.clone());
    thread::spawn(move || keeper.run());
    drop(host);
    let crew = Arc::new(crew);
    if let Some(source) = source {
        let crew = crew.clone();
        thread::spawn(move || follow(source, &crew));
    }
    let result = lifecycle::run(crew, board.clone(), file);
    board.close();
    log(result.as_ref().err().map_or("stopped", String::as_str));
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Tells everybody about changes of the settings.
fn follow(mut source: Source, crew: &Crew) {
    let mut last_problem = String::new();
    loop {
        source.wait();
        match source.changed() {
            Some(Ok(settings)) => {
                last_problem.clear();
                crew.tell(&Event::Settings { settings: Arc::new(settings), trying: source.is_trying() });
            }
            Some(Err(problem)) if problem != last_problem => {
                log(&format!("{problem}. Keeping the settings in use."));
                last_problem = problem;
            }
            Some(Err(_)) | None => {}
        }
    }
}
