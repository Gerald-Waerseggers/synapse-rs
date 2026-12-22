//! The settings window.
//!
//! "Apply" writes the file that the running program follows. Until then, changes are only tried on the devices: that
//! ends with this window. Only that program talks to the devices. What it knows about them, it writes down for this one
//! (see [`synapse_rs::status`]).

#![windows_subsystem = "windows"]

mod equalizer;
mod file_dialog;
mod headset;
mod macros;
mod mouse;
mod picture;
mod record;
mod watcher;
mod widgets;

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use synapse_rs::audio::Found;
use synapse_rs::devices::{HEADSETS, MICE};
use synapse_rs::lifecycle::Running;
use synapse_rs::settings::{self, Headset, MouseProfile, Parts, Profile, Settings, Trial, current};
use synapse_rs::status::{self, Status};
use synapse_rs::{autostart, sonic, synapse};

use watcher::{Combos, Seen, Watcher};
use widgets::{note, section, warning};

const TITLE: &str = "Synapse-rs Settings";

/// How long to wait at least before a change is tried on the devices, because a slider makes many of them.
const TRY: Duration = Duration::from_millis(100);
/// How often to look whether the program runs, what it says, and whether something else changed the file.
const LOOK: Duration = Duration::from_millis(500);

fn main() -> eframe::Result {
    if window::bring_to_front(TITLE) {
        return Ok(());
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let path = match arguments.as_slice() {
        [option, file] if option == "--settings" => Some(file.into()),
        _ => settings::default_path(),
    };
    let viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([1060.0, 780.0])
        .with_min_inner_size([940.0, 640.0])
        .with_icon(window::icon());
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("synapse-rs-settings", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, path)))))
}

/// The mice go by their numbers in the list of [`synapse_rs::devices`], and the headsets by their names in the settings.
#[derive(Clone, PartialEq, Eq)]
enum Tab {
    Mouse(usize),
    Headset(String),
    Macros,
    Setup,
}

struct App {
    path: Option<PathBuf>,
    watch: Option<settings::Watch>,
    /// What the file says, or what there is before it was written.
    saved: Settings,
    mistake: bool,
    /// What the window shows.
    edit: Settings,
    /// The devices that have settings only here, because the file has none for them.
    given: Vec<&'static str>,

    /// Not known until the devices are.
    tab: Option<Tab>,
    mouse: mouse::Page,
    headset: headset::Page,
    macros: macros::Page,

    watcher: Watcher,
    /// What the watcher knows of the outputs and microphones that somebody put together.
    combos: Combos,
    /// The next one of them, on the page "Setup".
    new_combo: Parts,
    seen: Seen,
    status: Status,
    starts_with_windows: bool,

    /// Whether to try changes on the devices.
    trying: bool,
    trial: Option<Trial>,
    tried: Settings,
    next_try: Instant,

    running: bool,
    next_look: Instant,
    message: Option<Message>,
}

struct Message {
    text: String,
    error: bool,
    since: Instant,
}

impl App {
    fn new(ctx: &egui::Context, path: Option<PathBuf>) -> Self {
        widgets::dress(ctx);
        let mut app = Self {
            watch: path.clone().map(settings::Watch::new),
            path,
            saved: Settings::default(),
            mistake: false,
            edit: Settings::default(),
            given: Vec::new(),
            tab: None,
            mouse: mouse::Page::new(),
            headset: headset::Page::new(),
            macros: macros::Page::new(),
            watcher: Watcher::start(ctx.clone()),
            combos: Combos::new(),
            new_combo: Parts::default(),
            seen: Seen::default(),
            status: Status::default(),
            starts_with_windows: false,
            trying: true,
            trial: None,
            tried: Settings::default(),
            next_try: Instant::now(),
            running: false,
            next_look: Instant::now(),
            message: None,
        };
        if app.path.is_none() {
            app.tell_problem("APPDATA is not set, so the settings cannot be saved.".into());
        }
        app
    }

    /// Takes over what the file says, but not over unsaved changes.
    fn read(&mut self) {
        let Some(path) = &self.path else { return };
        let file = Settings::load(path);
        self.mistake = file.is_err();
        match file {
            Ok(file) => {
                let file = file.unwrap_or_else(Settings::first);
                if self.edit == self.saved {
                    self.edit = file.clone();
                } else {
                    follow_profiles(&mut self.edit, &self.saved, &file);
                }
                self.saved = file;
                self.given.clear();
                self.message = self.message.take().filter(|message| !message.error);
            }
            Err(problem) => self.tell_problem(format!("{problem}. Apply replaces it.")),
        }
    }

    /// Gives settings to devices that have none yet, so that there is something to change.
    fn complete(&mut self) {
        for model in MICE.iter().filter(|model| self.seen.is_connected(model.id)) {
            if self.saved.mice.contains_key(model.id) {
                continue;
            }
            match self.seen.found.get(model.id) {
                Some(mouse) => {
                    self.given.push(model.id);
                    self.saved.mice.insert(model.id.into(), mouse.clone());
                    self.edit.mice.entry(model.id.into()).or_insert_with(|| mouse.clone());
                }
                None => self.watcher.read_mouse(model.id),
            }
        }
        for model in HEADSETS.iter().filter(|model| self.seen.is_connected(model.id)) {
            if !self.saved.headsets.contains_key(model.id) {
                self.given.push(model.id);
                self.saved.headsets.insert(model.id.into(), Headset::default());
                self.edit.headsets.entry(model.id.into()).or_default();
            }
        }
    }

    fn unsaved(&self) -> bool {
        self.edit != self.saved || self.mistake
    }

    fn tell(&mut self, text: &str) {
        self.message = Some(Message { text: text.into(), error: false, since: Instant::now() });
    }

    fn tell_problem(&mut self, text: String) {
        self.message = Some(Message { text, error: true, since: Instant::now() });
    }

    /// Keeps up with the devices, the program, the file and the clock.
    fn look_around(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(LOOK);
        self.seen = self.watcher.seen();
        if Instant::now() < self.next_look {
            return;
        }
        self.next_look = Instant::now() + LOOK;
        self.running = Running::find().is_some();
        self.starts_with_windows = autostart::is_on();
        self.status = match &self.path {
            Some(path) if self.running => status::load(path),
            _ => Status::default(),
        };
        if self.watch.as_mut().is_some_and(settings::Watch::changed) {
            self.read();
        }
        self.complete();
        if self.message.as_ref().is_some_and(|message| !message.error && message.since.elapsed().as_secs() >= 8) {
            self.message = None;
        }
    }

    /// Tells the watcher which outputs and microphones to look for.
    fn follow_combos(&mut self) {
        let parts = |(id, headset): (&String, &Headset)| Some((id.clone(), headset.parts.clone()?));
        let combos: Combos = self.edit.headsets.iter().filter_map(parts).collect();
        if combos != self.combos {
            self.combos.clone_from(&combos);
            self.watcher.follow_combos(combos);
        }
    }

    /// Makes a page for the output and the microphone that were chosen.
    fn add_combo(&mut self) {
        let mut parts = std::mem::take(&mut self.new_combo);
        let Some(part) = parts.output.as_ref().or(parts.microphone.as_ref()) else { return };
        // From "Headset (CX31993+MAX97220 HiFiAudio)" only what is in the brackets, because the rest is always similar.
        let name = part.name.split_once(" (").and_then(|(_, card)| card.strip_suffix(')')).unwrap_or(&part.name);
        parts.name = name.chars().take(40).collect();
        let id = id_for(&parts.name, |id| {
            self.edit.headsets.contains_key(id) || HEADSETS.iter().any(|model| model.id == id)
        });
        let is_surround = parts.output.as_ref().is_some_and(|output| sonic::is_on(&output.id));
        let mut headset = Headset::of(parts);
        headset.profiles[0].surround.on = is_surround;
        self.edit.headsets.insert(id.clone(), headset);
        self.tab = Some(Tab::Headset(id));
    }

    /// Lets the running program use unsaved changes.
    fn try_on(&mut self) {
        let Some(path) = &self.path else { return };
        if !(self.running && self.trying && self.unsaved()) {
            self.trial = None;
            return;
        }
        if self.trial.is_some() && self.tried == self.edit || Instant::now() < self.next_try {
            return;
        }
        self.next_try = Instant::now() + TRY;
        let settings = to_write(&self.edit, &self.saved, &self.given);
        let result = match &self.trial {
            Some(trial) => trial.change(&settings),
            None => Trial::start(&settings, path).map(|trial| self.trial = Some(trial)),
        };
        match result {
            Ok(()) => self.tried = self.edit.clone(),
            Err(problem) => self.tell_problem(problem),
        }
    }

    fn apply(&mut self) {
        let Some(path) = &self.path else { return };
        let settings = to_write(&self.edit, &self.saved, &self.given);
        match settings.save(path) {
            Ok(()) => {
                self.given.retain(|id| !settings.has(id));
                self.saved = self.edit.clone();
                self.mistake = false;
                self.tell(if self.running {
                    "Saved."
                } else {
                    "Saved. The devices get these settings when the program starts."
                });
            }
            Err(problem) => self.tell_problem(problem),
        }
    }

    /// Starts the program, which is next to this one.
    fn start_program(&mut self) {
        let start = || {
            let mut program = Command::new(std::env::current_exe()?.with_file_name("synapse-rs.exe"));
            if self.path != settings::default_path()
                && let Some(path) = &self.path
            {
                program.arg("--settings").arg(path);
            }
            program.spawn()
        };
        match start() {
            Ok(_) => self.tell("Starting..."),
            Err(problem) => self.tell_problem(format!("Could not start synapse-rs.exe: {problem}")),
        }
    }

    /// The pages there are now: one for each device that is plugged in or has settings, and two more.
    fn all_tabs(&self) -> Vec<(Tab, String)> {
        let mice = MICE.iter().enumerate();
        let mice = mice.filter(|(_, model)| self.seen.is_connected(model.id) || self.edit.mice.contains_key(model.id));
        let headsets = HEADSETS.iter();
        let headsets = headsets
            .filter(|model| self.seen.is_connected(model.id) || self.edit.headsets.contains_key(model.id))
            .map(|model| (Tab::Headset(model.id.into()), model.name.into()));
        let combos = self.edit.headsets.iter();
        let combos = combos.filter_map(|(id, one)| Some((Tab::Headset(id.clone()), one.parts.as_ref()?.name.clone())));
        let more = [(Tab::Macros, "Macros".into()), (Tab::Setup, "Setup".into())];
        let mice = mice.map(|(index, model)| (Tab::Mouse(index), model.name.into()));
        mice.chain(headsets).chain(combos).chain(more).collect()
    }

    fn tabs(&mut self, ui: &mut egui::Ui, all: &[(Tab, String)]) {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in all {
                let is_chosen = self.tab.as_ref() == Some(tab);
                let button = egui::Button::selectable(is_chosen, RichText::new(label).size(15.0));
                if ui.add(button.min_size(Vec2::new(100.0, 30.0))).clicked() {
                    self.tab = Some(tab.clone());
                    self.mouse.rest();
                    self.macros.rest();
                }
            }
            if self.seen.is_synapse_running {
                ui.add_space(12.0);
                ui.colored_label(ui.visuals().warn_fg_color, "Synapse is running too.")
                    .on_hover_text("Both change the same devices. Quit Synapse with its icon next to the clock.");
            }
        });
        ui.add_space(4.0);
    }

    fn setup(&mut self, ui: &mut egui::Ui) {
        section(ui, "Program");
        let start = ui.checkbox(&mut self.starts_with_windows, "Start when I sign in to Windows");
        if start.on_hover_text("This changes at once, without Apply.").changed()
            && let Err(problem) = autostart::set(self.starts_with_windows)
        {
            self.tell_problem(problem);
        }
        ui.add_space(4.0);
        note(
            ui,
            "synapse-rs has to run for macros, for functions that need the PC, for profiles that belong to programs \
             and for the headset. What the mouse can do by itself is stored in the mouse.",
        );

        section(ui, "Synapse");
        if self.seen.is_synapse_running {
            warning(
                ui,
                "Synapse is running. It keeps changing the same devices, so buttons and sound may not do what is set \
                 here. Quit it with its icon next to the clock.",
            );
        } else {
            note(ui, "Synapse is not running, so it does not get in the way.");
        }
        ui.add_space(6.0);
        if ui.button("Take over the settings from Synapse").clicked() {
            match synapse::settings() {
                Some(theirs) => {
                    self.edit.mice.extend(theirs.mice);
                    self.edit.headsets.extend(theirs.headsets);
                    for one in theirs.macros {
                        if !self.edit.macros.iter().any(|own| own.name == one.name) {
                            self.edit.macros.push(one);
                        }
                    }
                    self.tell("These are the settings from Synapse. Apply keeps them.");
                }
                None => self.tell_problem("Synapse has no settings for these devices.".into()),
            }
        }
        ui.add_space(4.0);
        note(
            ui,
            "Replaces all profiles of the mouse and the headset. The steps of macros stay behind: record them again.",
        );

        section(ui, "Other headsets");
        note(
            ui,
            "Any output and any microphone can be used together, for example a headset at a USB adapter. They get \
             surround sound, an equalizer, effects and your own voice as well.",
        );
        ui.add_space(6.0);
        let taken = self.combos.values().flat_map(|parts| [&parts.output, &parts.microphone]).flatten();
        let taken: Vec<String> = taken.map(|part| part.id.clone()).collect();
        let before = self.new_combo.output.clone();
        headset::choose_parts(ui, &mut self.new_combo, false, &taken, &self.seen);
        if let Some(output) = &self.new_combo.output
            && self.new_combo.output != before
        {
            // Mostly the microphone belongs to the same device.
            let is_its_own = |found: &&Found| found.is_microphone && found.part.device == output.device;
            let found = self.seen.others.iter().filter(|found| !taken.contains(&found.part.id)).find(is_its_own);
            self.new_combo.microphone = found.map(|found| found.part.clone());
        }
        let is_chosen = self.new_combo.output.is_some() || self.new_combo.microphone.is_some();
        if ui.add_enabled(is_chosen, egui::Button::new("Add")).clicked() {
            self.add_combo();
        }
        if self.seen.has_effects {
            ui.add_space(8.0);
            let button = egui::Button::new("Remove the effects from Windows");
            let hint = "Removes the equalizer and the effects of these headsets. Windows asks an administrator, and \
                        all sound stops for a moment.";
            if ui.add_enabled(!self.seen.is_installing, button).on_hover_text(hint).clicked() {
                self.watcher.remove_effects();
            }
            if !self.seen.effects_problem.is_empty() {
                warning(ui, &format!("{}.", self.seen.effects_problem));
            }
        }

        section(ui, "Devices");
        widgets::grid("devices").num_columns(3).show(ui, |ui| {
            let mice = MICE.iter().map(|model| {
                (model.id, model.name, self.status.mice.get(model.id).map(|status| status.firmware.clone()))
            });
            let headsets = HEADSETS.iter().map(|model| {
                (model.id, model.name, self.status.headsets.get(model.id).map(|status| status.firmware.clone()))
            });
            let combos = self.combos.iter().map(|(id, parts)| (id.as_str(), parts.name.as_str(), None));
            for (id, name, firmware) in mice.chain(headsets).chain(combos) {
                ui.label(name);
                ui.weak(if self.seen.is_connected(id) { "plugged in" } else { "not plugged in" });
                let firmware = firmware.filter(|firmware| !firmware.is_empty());
                ui.weak(firmware.map(|firmware| format!("firmware {firmware}")).unwrap_or_default());
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        let folder = self.path.as_ref().and_then(|path| path.parent());
        if ui
            .add_enabled(
                folder.is_some_and(|folder| folder.exists()),
                egui::Button::new("Open the folder with the settings"),
            )
            .clicked()
            && let Some(folder) = folder
        {
            _ = Command::new("explorer").arg(folder).spawn();
        }
        ui.add_space(12.0);
    }

    fn actions(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            let (dot, text) = if self.running {
                (Color32::from_rgb(64, 200, 96), "Running")
            } else {
                (Color32::from_gray(128), "Not running")
            };
            let (place, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            ui.painter().circle_filled(place.center(), 5.0, dot);
            ui.label(text);
            if self.running {
                ui.add_space(8.0);
                ui.checkbox(&mut self.trying, "Try changes on the devices")
                    .on_hover_text("Uses what you change here at once. Without Apply it goes back.");
            } else if ui.button("Start").on_hover_text("Starts the program that looks after the devices").clicked() {
                self.start_program();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let unsaved = self.unsaved();
                let button = |label: RichText, width| egui::Button::new(label).min_size(Vec2::new(width, 28.0));
                let apply = button(RichText::new("Apply").strong(), 88.0);
                if ui
                    .add_enabled(unsaved && self.path.is_some(), apply)
                    .on_hover_text("Saves the settings (Ctrl+S)")
                    .clicked()
                {
                    self.apply();
                }
                if ui.add_enabled(self.edit != self.saved, button("Revert".into(), 0.0)).clicked() {
                    self.edit = self.saved.clone();
                }
                if let Some((profile, usual)) = self.with_defaults() {
                    let hint = format!("Sets everything in the profile \"{profile}\" to the usual values");
                    if ui.add_enabled(usual != self.edit, button("Defaults".into(), 0.0)).on_hover_text(hint).clicked()
                    {
                        self.edit = usual;
                    }
                }
                ui.add_space(8.0);
                let (text, color) = match &self.message {
                    Some(message) if message.error => (message.text.as_str(), ui.visuals().error_fg_color),
                    _ if unsaved && self.trial.is_some() => {
                        ("In use on the devices, not saved", ui.visuals().warn_fg_color)
                    }
                    _ if unsaved => ("Unsaved changes", ui.visuals().warn_fg_color),
                    Some(message) => (message.text.as_str(), ui.visuals().weak_text_color()),
                    None => return,
                };
                ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
            });
        });
    }

    /// The profile on this page, and the settings with that one as it is at first.
    fn with_defaults(&self) -> Option<(String, Settings)> {
        let mut edit = self.edit.clone();
        let name = match self.tab.as_ref()? {
            Tab::Mouse(index) => {
                let mouse = edit.mice.get_mut(MICE[*index].id)?;
                let profile = current(&mouse.profiles, &mouse.profile, "");
                reset(mouse.profiles.get_mut(profile)?, MouseProfile::default())
            }
            Tab::Headset(id) => {
                let headset = edit.headsets.get_mut(id)?;
                let (profile, usual) = (current(&headset.profiles, &headset.profile, ""), headset.usual_profile());
                reset(headset.profiles.get_mut(profile)?, usual)
            }
            Tab::Macros | Tab::Setup => return None,
        };
        Some((name, edit))
    }
}

/// What goes to the file or is tried: everything but the devices that the file does not have and that nobody changed.
/// Nobody asked for the settings that the window gave them, so they stay as they are.
fn to_write(edit: &Settings, saved: &Settings, given: &[&str]) -> Settings {
    let mut settings = edit.clone();
    let is_untouched = |id: &String| given.contains(&id.as_str());
    settings.mice.retain(|id, mouse| !(is_untouched(id) && saved.mice.get(id) == Some(mouse)));
    settings.headsets.retain(|id, headset| !(is_untouched(id) && saved.headsets.get(id) == Some(headset)));
    settings
}

/// A name for the settings file with small letters, digits and dashes, which is not taken yet.
fn id_for(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let name = name.to_lowercase();
    let words = name.split(|letter: char| !letter.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    let id = words.collect::<Vec<_>>().join("-");
    let id = if id.is_empty() { "headset".into() } else { id };
    widgets::free_name(&id, |id| is_taken(&id.replace(' ', "-"))).replace(' ', "-")
}

/// Makes a profile a usual one, but keeps its name and its programs.
fn reset<P: Profile>(profile: &mut P, usual: P) -> String {
    let mut before = std::mem::replace(profile, usual);
    let name = before.name().clone();
    profile.name().clone_from(&name);
    *profile.programs_mut() = before.programs().to_vec();
    name
}

/// Goes to the profiles that a button or the icon next to the clock chose in the meantime.
fn follow_profiles(edit: &mut Settings, before: &Settings, now: &Settings) {
    for (id, mouse) in &now.mice {
        let is_new = before.mice.get(id).is_none_or(|before| before.profile != mouse.profile);
        if let Some(edit) = edit.mice.get_mut(id).filter(|_| is_new) {
            edit.profile.clone_from(&mouse.profile);
        }
    }
    for (id, headset) in &now.headsets {
        let is_new = before.headsets.get(id).is_none_or(|before| before.profile != headset.profile);
        if let Some(edit) = edit.headsets.get_mut(id).filter(|_| is_new) {
            edit.profile.clone_from(&headset.profile);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.look_around(ui.ctx());
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) && self.unsaved() {
            self.apply();
        }
        self.follow_combos();
        let tabs = self.all_tabs();
        // The page of a headset goes with it.
        self.tab.take_if(|tab| !tabs.iter().any(|(other, _)| other == tab));
        // The first device is there a moment after the window.
        if self.tab.is_none() && !self.seen.connected.is_empty() {
            self.tab = tabs.first().map(|(tab, _)| tab.clone());
        }

        egui::Panel::top("tabs").show(ui, |ui| self.tabs(ui, &tabs));
        egui::Panel::bottom("actions").show(ui, |ui| {
            ui.add_space(6.0);
            self.actions(ui);
            ui.add_space(6.0);
        });
        match self.tab.clone() {
            Some(Tab::Mouse(index)) => {
                let model = &MICE[index];
                let status = self.status.mice.get(model.id);
                let is_connected = self.seen.is_connected(model.id);
                self.mouse.show(ui, model, &mut self.edit, status, is_connected);
            }
            Some(Tab::Headset(id)) => {
                let status = self.status.headsets.get(&id);
                self.headset.show(ui, &id, &mut self.edit, status, &self.watcher, &self.seen);
            }
            Some(Tab::Macros) => self.macros.show(ui, &mut self.edit),
            Some(Tab::Setup) => {
                _ = egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        ui.set_max_width(620.0);
                        self.setup(ui);
                    });
                })
            }
            None => {
                _ = egui::CentralPanel::default().show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.weak("No device is plugged in that this program knows. \"Setup\" can add others.")
                    });
                })
            }
        }
        self.try_on();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headsets_get_short_names_in_the_file() {
        let taken = |id: &str| ["cx31993-max97220-hifiaudio", "headset"].contains(&id);
        assert_eq!(id_for("CX31993+MAX97220 HiFiAudio", taken), "cx31993-max97220-hifiaudio-2");
        assert_eq!(id_for("Größe", taken), "gr-e");
        assert_eq!(id_for("耳机", taken), "headset-2");
    }

    #[test]
    fn a_device_that_nobody_changed_is_not_written() {
        let (mouse, headset) = (MICE[0].id, HEADSETS[0].id);
        // The file has the mouse, and the window gave the headset something to show.
        let mut saved = Settings::default();
        saved.mice.insert(mouse.into(), Default::default());
        saved.headsets.insert(headset.into(), Default::default());
        let given = [headset];

        let mut edit = saved.clone();
        edit.mice.get_mut(mouse).unwrap().sleep_after = 9;
        let written = to_write(&edit, &saved, &given);
        assert_eq!(written.mice, edit.mice);
        assert!(!written.has(headset));

        edit.headsets.get_mut(headset).unwrap().profiles[0].sidetone.on = true;
        assert_eq!(to_write(&edit, &saved, &given), edit);
        // Once the file has it, it stays there.
        assert_eq!(to_write(&saved, &saved, &[]), saved);
    }
}

/// What the libraries do not do for a window.
mod window {
    use eframe::egui::IconData;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow};
    use windows::core::HSTRING;

    /// Shows the window with this title, if there is one.
    pub fn bring_to_front(title: &str) -> bool {
        let Ok(window) = (unsafe { FindWindowW(None, &HSTRING::from(title)) }) else { return false };
        unsafe {
            if IsIconic(window).as_bool() {
                _ = ShowWindow(window, SW_RESTORE);
            }
            _ = SetForegroundWindow(window);
        }
        true
    }

    /// The picture of 64 x 64 pixels in the icon file. It is a plain bitmap, stored from the bottom up.
    pub fn icon() -> IconData {
        const FILE: &[u8] = include_bytes!("../../../assets/synapse-rs.ico");
        const SIZE: usize = 64;
        const BITMAP_HEADER: usize = 40;
        let entries = FILE[6..].as_chunks::<16>().0;
        let entry = entries.iter().find(|entry| usize::from(entry[0]) == SIZE).expect("the icon has this size");
        let start = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize + BITMAP_HEADER;
        let rows = FILE[start..][..4 * SIZE * SIZE].chunks(4 * SIZE).rev();
        let rgba = rows.flat_map(|row| row.as_chunks().0.iter().flat_map(|&[b, g, r, a]| [r, g, b, a])).collect();
        IconData { rgba, width: SIZE as u32, height: SIZE as u32 }
    }
}
