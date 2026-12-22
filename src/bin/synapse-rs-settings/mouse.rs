//! The page of a mouse.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, PointerButton, RichText, Slider, TextEdit, Ui, Vec2};
use synapse_rs::action::{Action, Click, Dpi, Media, Play, Shortcut, Sound, Switch};
use synapse_rs::devices::{Button, MouseModel, RAZER};
use synapse_rs::hid::{self, Listener};
use synapse_rs::keys::{Key, Keys};
use synapse_rs::mouse::button_of;
use synapse_rs::settings::{Lift, MouseProfile, Settings, current};
use synapse_rs::status;

use crate::record::KeyCatcher;
use crate::widgets::{self, ProfileRow, choices, grid, list, note, section, warning};
use crate::{file_dialog, picture};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Buttons,
    Sensitivity,
    Power,
}

pub struct Page {
    part: Part,
    hypershift: bool,
    /// The number of the button that was clicked on last.
    chosen: usize,
    profiles: ProfileRow,
    /// While it is there, the keys that are pressed are for that button.
    catcher: Option<KeyCatcher>,
    /// The last change would have left the mouse without a left click.
    refused: bool,
    file: Option<Receiver<String>>,
    ear: Ear,
}

/// What a button can do, in groups.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Click,
    Key,
    Media,
    Windows,
    Dpi,
    Macro,
    Profile,
    Open,
    Text,
    Sound,
    Hypershift,
    Off,
}

impl Kind {
    const ALL: &[Self] = &[
        Self::Click,
        Self::Key,
        Self::Macro,
        Self::Media,
        Self::Windows,
        Self::Dpi,
        Self::Profile,
        Self::Open,
        Self::Text,
        Self::Sound,
        Self::Hypershift,
        Self::Off,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Click => "Mouse button or wheel",
            Self::Key => "Keyboard key",
            Self::Media => "Media key",
            Self::Windows => "Windows shortcut",
            Self::Dpi => "Sensitivity",
            Self::Macro => "Macro",
            Self::Profile => "Profile",
            Self::Open => "Open something",
            Self::Text => "Type a text",
            Self::Sound => "Headset and microphone",
            Self::Hypershift => "Hypershift",
            Self::Off => "Nothing",
        }
    }

    fn of(action: &Action) -> Self {
        match action {
            Action::Off => Self::Off,
            Action::Click(_) | Action::TurboClick { .. } => Self::Click,
            Action::Key(_) | Action::TurboKey { .. } => Self::Key,
            Action::Media(_) => Self::Media,
            Action::Windows(_) => Self::Windows,
            Action::Dpi(_) => Self::Dpi,
            Action::Hypershift => Self::Hypershift,
            Action::Macro { .. } => Self::Macro,
            Action::Profile(_) => Self::Profile,
            Action::Open { .. } => Self::Open,
            Action::Text(_) => Self::Text,
            Action::Sound(_) => Self::Sound,
        }
    }

    /// What a button does right after somebody chose the group.
    fn first(self, button: &Button, macros: &[String]) -> Action {
        match self {
            Self::Click => match button.usual() {
                usual @ Action::Click(_) => usual,
                _ => Action::Click(Click::Left),
            },
            Self::Key => Action::Key(Keys::default()),
            Self::Media => Action::Media(Media::default()),
            Self::Windows => Action::Windows(Shortcut::default()),
            Self::Dpi => Action::Dpi(Dpi::CycleUp),
            Self::Macro => Action::Macro { name: macros.first().cloned().unwrap_or_default(), play: Play::default() },
            Self::Profile => Action::Profile(Switch::Next),
            Self::Open => Action::Open { file: String::new(), arguments: String::new() },
            Self::Text => Action::Text(String::new()),
            Self::Sound => Action::Sound(Sound::default()),
            Self::Hypershift => Action::Hypershift,
            Self::Off => Action::Off,
        }
    }
}

const HYPERSHIFT: &str = "While a button with Hypershift is held, all others do what is set for the second layer.";

impl Page {
    pub fn new() -> Self {
        Self {
            part: Part::Buttons,
            hypershift: false,
            chosen: 0,
            profiles: ProfileRow::default(),
            catcher: None,
            refused: false,
            file: None,
            ear: Ear { listener: None, heard: Arc::default(), next_try: Instant::now() },
        }
    }

    /// Lets go of the keyboard, for when something else is shown.
    pub fn rest(&mut self) {
        self.catcher = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        model: &'static MouseModel,
        settings: &mut Settings,
        status: Option<&status::Mouse>,
        is_connected: bool,
    ) {
        let macros: Vec<String> = settings.macros.iter().map(|one| one.name.clone()).collect();
        let Some(mouse) = settings.mice.get_mut(model.id) else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.centered_and_justified(|ui| ui.label("Move the mouse, so that it tells what it is set to."));
            });
            return;
        };

        egui::Panel::top("profile").show(ui, |ui| {
            ui.add_space(5.0);
            let usual = MouseProfile::default();
            if let Some((old, new)) = self.profiles.show(ui, &mut mouse.profiles, &mut mouse.profile, &usual) {
                let layers = mouse.profiles.iter_mut().flat_map(|one| [&mut one.buttons, &mut one.hypershift]);
                for action in layers.flat_map(|layer| layer.values_mut()) {
                    if *action == Action::Profile(Switch::To(old.clone())) {
                        *action = Action::Profile(Switch::To(new.clone()));
                    }
                }
            }
            ui.add_space(5.0);
        });

        let index = current(&mouse.profiles, &mouse.profile, "");
        let names: Vec<String> = mouse.profiles.iter().map(|profile| profile.name.clone()).collect();
        egui::Panel::left("settings").resizable(false).exact_size(344.0).show(ui, |ui| {
            ui.add_space(8.0);
            let parts = [(Part::Buttons, "Buttons"), (Part::Sensitivity, "Sensitivity"), (Part::Power, "Power")];
            let parts = if model.wireless { &parts[..] } else { &parts[..2] };
            widgets::row(ui, parts, &mut self.part);
            if self.part != Part::Buttons {
                self.catcher = None;
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.part {
                Part::Buttons => self.button(ui, model, &mut mouse.profiles[index], &names, &macros),
                Part::Sensitivity => {
                    sensitivity(ui, model, &mut mouse.profiles[index], status);
                    if model.sensor.is_some() {
                        lift(ui, &mut mouse.lift);
                    }
                }
                Part::Power => power(ui, mouse, status),
            });
        });

        self.ear.listen(ui, model, is_connected);
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(describe(status, is_connected)).weak());
            });
            let profile = &mouse.profiles[index];
            let actions: Vec<Action> =
                model.buttons.iter().map(|button| profile.action(model, button, self.hypershift)).collect();
            let normal: Vec<Action> = model.buttons.iter().map(|button| profile.action(model, button, false)).collect();
            let heard = self.ear.heard(ui, &normal).filter(|(_, hypershift)| *hypershift == self.hypershift);
            let before = self.chosen;
            picture::show(ui, model, &actions, &mut self.chosen, heard.map(|(index, _)| index));
            if self.chosen != before {
                (self.catcher, self.refused, self.part) = (None, false, Part::Buttons);
            }
        });
    }

    fn button(
        &mut self,
        ui: &mut Ui,
        model: &MouseModel,
        profile: &mut MouseProfile,
        profiles: &[String],
        macros: &[String],
    ) {
        ui.add_space(8.0);
        let before = self.hypershift;
        widgets::row(ui, &[(false, "Normal"), (true, "With Hypershift")], &mut self.hypershift);
        if self.hypershift != before {
            (self.catcher, self.refused) = (None, false);
        }
        let button = &model.buttons[self.chosen];
        section(ui, button.name);
        if self.hypershift && profile.action(model, button, false) == Action::Hypershift {
            return note(ui, "This is the button for Hypershift, so it does the same in both layers.");
        }

        let before = profile.action(model, button, self.hypershift);
        let mut action = before.clone();
        let mut kind = Kind::of(&action);
        grid("kind").show(ui, |ui| choices(ui, "Does", "", Kind::ALL, Kind::label, &mut kind));
        if kind != Kind::of(&action) {
            action = kind.first(button, macros);
            self.catcher = (kind == Kind::Key).then(|| KeyCatcher::start(ui.ctx().clone()).ok()).flatten();
        }
        ui.add_space(8.0);
        match &mut action {
            Action::Off => note(ui, "The button does nothing."),
            Action::Hypershift => note(ui, HYPERSHIFT),
            Action::Click(_) | Action::TurboClick { .. } => click(ui, &mut action),
            Action::Key(_) | Action::TurboKey { .. } => self.key(ui, &mut action),
            Action::Media(media) => list(ui, "Media key", Media::ALL, Media::label, media),
            Action::Windows(shortcut) => list(ui, "Shortcut", Shortcut::ALL, Shortcut::label, shortcut),
            Action::Dpi(dpi) => sensitivity_of(ui, model, profile, dpi),
            Action::Macro { name, play } => macro_of(ui, macros, name, play),
            Action::Profile(switch) => profile_of(ui, profiles, switch),
            Action::Open { file, arguments } => self.open(ui, file, arguments),
            Action::Text(text) => {
                ui.add(TextEdit::multiline(text).desired_rows(4).desired_width(f32::INFINITY).hint_text("The text"))
                    .accessible_name("Text");
                note(ui, "It is typed where the cursor is, letter by letter.");
            }
            Action::Sound(sound) => {
                list(ui, "What to do", Sound::ALL, Sound::label, sound);
                note(ui, "This is about the headset's profile in use and the microphone that Windows uses.");
            }
        }

        ui.add_space(12.0);
        let usual = button.usual();
        let label = format!("Back to \"{}\"", usual.label());
        if ui.add_enabled(action != usual, egui::Button::new(label)).clicked() {
            action = usual;
            self.catcher = None;
        }
        if action != before {
            self.refused = !set(profile, model, button, self.hypershift, action);
        }
        if self.refused {
            ui.add_space(6.0);
            warning(ui, "One button has to be the left click. Give that to another button first.");
        }
        if !self.hypershift && !model.buttons.iter().any(|one| profile.action(model, one, false) == Action::Hypershift)
        {
            ui.add_space(12.0);
            note(ui, "There is a second layer of functions. Choose Hypershift for a button to reach it.");
        }
    }

    fn key(&mut self, ui: &mut Ui, action: &mut Action) {
        let (mut keys, mut per_second) = match action {
            Action::TurboKey { keys, per_second } => (*keys, Some(*per_second)),
            Action::Key(keys) => (*keys, None),
            _ => return,
        };
        if let Some(catcher) = &mut self.catcher {
            if let Some(pressed) = widgets::catch(ui, catcher) {
                keys = pressed.unwrap_or(keys);
                self.catcher = None;
            }
        } else {
            ui.horizontal(|ui| {
                let label = if keys == Keys::default() { "No key yet".into() } else { keys.label() };
                ui.label(RichText::new(label).size(17.0).strong());
                if ui.button("Press other keys").clicked() {
                    self.catcher = KeyCatcher::start(ui.ctx().clone()).ok();
                }
            });
        }
        ui.add_space(8.0);
        note(ui, "Or choose them here, for keys that this keyboard does not have or that Windows keeps to itself:");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (bit, name) in [(1, "Ctrl"), (2, "Shift"), (4, "Alt"), (8, "Win")] {
                let mut is_on = keys.modifiers & bit != 0;
                if ui.checkbox(&mut is_on, name).changed() {
                    keys.modifiers ^= bit;
                }
            }
        });
        let text = keys.key.map_or("No other key".into(), Key::label);
        let all = egui::ComboBox::from_id_salt("key").width(200.0).height(420.0).selected_text(text);
        let all = all.show_ui(ui, |ui| {
            ui.selectable_value(&mut keys.key, None, "No other key");
            for key in Key::all().filter(|key| key.modifier().is_none()) {
                ui.selectable_value(&mut keys.key, Some(key), key.label());
            }
        });
        all.response.accessible_name("Key");
        turbo(ui, &mut per_second);
        *action = match per_second {
            Some(per_second) => Action::TurboKey { keys, per_second },
            None => Action::Key(keys),
        };
    }

    fn open(&mut self, ui: &mut Ui, file: &mut String, arguments: &mut String) {
        if let Some(chosen) = &self.file {
            match chosen.try_recv() {
                Ok(chosen) => (*file, self.file) = (chosen, None),
                Err(mpsc::TryRecvError::Disconnected) => self.file = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let field =
            TextEdit::singleline(file).desired_width(f32::INFINITY).hint_text("A program, file, folder or website");
        ui.add(field).accessible_name("What to open");
        ui.add_space(4.0);
        if ui.add_enabled(self.file.is_none(), egui::Button::new("Choose a file...")).clicked() {
            let (sender, chosen) = mpsc::channel();
            let window = ui.ctx().clone();
            self.file = Some(chosen);
            // While its window is open, this one goes on.
            thread::spawn(move || {
                _ = file_dialog::open().map(|file| sender.send(file));
                drop(sender);
                window.request_repaint();
            });
        }
        ui.add_space(6.0);
        let name = ui.label("Options for the program").on_hover_text("What would come after its name in a terminal");
        ui.add(TextEdit::singleline(arguments).desired_width(f32::INFINITY)).labelled_by(name.id);
    }
}

/// Sets what a button does. That is not possible when nothing would be a left click any more.
fn set(profile: &mut MouseProfile, model: &MouseModel, button: &Button, hypershift: bool, action: Action) -> bool {
    let before = profile.buttons.clone();
    let layer = if hypershift { &mut profile.hypershift } else { &mut profile.buttons };
    if action == button.usual() {
        layer.remove(button.id);
    } else {
        layer.insert(button.id.into(), action);
    }
    let is_possible = profile.has_left_click(model);
    if !is_possible {
        profile.buttons = before;
    }
    is_possible
}

/// Whether something happens again and again, and how often.
fn turbo(ui: &mut Ui, per_second: &mut Option<u8>) {
    ui.add_space(8.0);
    let mut is_on = per_second.is_some();
    if ui.checkbox(&mut is_on, "Again and again while the button is held").changed() {
        *per_second = is_on.then_some(7);
    }
    if let Some(per_second) = per_second {
        ui.add(Slider::new(per_second, 1..=50).suffix(" times per second")).accessible_name("Times per second");
    }
}

fn click(ui: &mut Ui, action: &mut Action) {
    let (mut click, mut per_second) = match action {
        Action::TurboClick { button, per_second } => (*button, Some(*per_second)),
        Action::Click(click) => (*click, None),
        _ => return,
    };
    list(ui, "Button", Click::ALL, Click::label, &mut click);
    if click == Click::Double {
        per_second = None;
    } else {
        turbo(ui, &mut per_second);
    }
    *action = match per_second {
        Some(per_second) => Action::TurboClick { button: click, per_second },
        None => Action::Click(click),
    };
}

fn sensitivity_of(ui: &mut Ui, model: &MouseModel, profile: &MouseProfile, dpi: &mut Dpi) {
    #[derive(Clone, Copy, PartialEq)]
    enum Way {
        CycleUp,
        CycleDown,
        Up,
        Down,
        Stage,
        Clutch,
        Wheel,
    }
    const WAYS: &[Way] = &[Way::CycleUp, Way::CycleDown, Way::Up, Way::Down, Way::Stage, Way::Clutch, Way::Wheel];
    let label = |way| match way {
        Way::CycleUp => "Next step, then the first",
        Way::CycleDown => "Previous step, then the last",
        Way::Up => "One step up",
        Way::Down => "One step down",
        Way::Stage => "One of the steps",
        Way::Clutch => "Another one while held",
        Way::Wheel => "Turn the wheel while held",
    };
    let before = match dpi {
        Dpi::CycleUp => Way::CycleUp,
        Dpi::CycleDown => Way::CycleDown,
        Dpi::Up => Way::Up,
        Dpi::Down => Way::Down,
        Dpi::Stage(_) => Way::Stage,
        Dpi::Clutch(_) => Way::Clutch,
        Dpi::Wheel => Way::Wheel,
    };
    let mut way = before;
    list(ui, "How", WAYS, label, &mut way);
    if way != before {
        *dpi = match way {
            Way::CycleUp => Dpi::CycleUp,
            Way::CycleDown => Dpi::CycleDown,
            Way::Up => Dpi::Up,
            Way::Down => Dpi::Down,
            Way::Stage => Dpi::Stage(1),
            Way::Clutch => Dpi::Clutch(model.fit_dpi(400)),
            Way::Wheel => Dpi::Wheel,
        };
    }
    ui.add_space(6.0);
    match dpi {
        Dpi::Stage(stage) => {
            let steps: Vec<(u8, String)> = (1..).zip(profile.dpi.iter().map(u16::to_string)).collect();
            widgets::row(ui, &steps, stage);
        }
        Dpi::Clutch(dpi) => {
            dpi_slider(ui, model, dpi, "Sensitivity while held");
            note(ui, "Good for aiming: the pointer moves slower for as long as the button is held.");
        }
        Dpi::Wheel => note(ui, "While the button is held, the wheel changes the step in use. The PC does this."),
        _ => {}
    }
}

fn dpi_slider(ui: &mut Ui, model: &MouseModel, dpi: &mut u16, name: &str) {
    let slider = Slider::new(dpi, model.lowest_dpi..=model.highest_dpi).logarithmic(true).suffix(" DPI");
    let response = ui.scope(|ui| {
        ui.spacing_mut().slider_width = 150.0;
        ui.add(slider.smart_aim(false)).accessible_name(name)
    });
    if response.inner.changed() {
        *dpi = model.fit_dpi(*dpi);
    }
}

fn macro_of(ui: &mut Ui, macros: &[String], name: &mut String, play: &mut Play) {
    #[derive(Clone, Copy, PartialEq)]
    enum Way {
        Once,
        Times,
        WhileHeld,
        Toggle,
        Sequence,
    }
    const WAYS: &[Way] = &[Way::Once, Way::Times, Way::WhileHeld, Way::Toggle, Way::Sequence];
    let label = |way| match way {
        Way::Once => "Once",
        Way::Times => "Several times",
        Way::WhileHeld => "Again and again while held",
        Way::Toggle => "Until the next press",
        Way::Sequence => "One key with each press",
    };
    if macros.is_empty() {
        return note(ui, "There are no macros yet. Make one on the page \"Macros\", and then choose it here.");
    }
    let before = match play {
        Play::Once => Way::Once,
        Play::Times(_) => Way::Times,
        Play::WhileHeld => Way::WhileHeld,
        Play::Toggle => Way::Toggle,
        Play::Sequence => Way::Sequence,
    };
    let mut way = before;
    grid("macro").show(ui, |ui| {
        ui.label("Macro");
        widgets::names(ui, "Macro", macros, name);
        ui.end_row();
        choices(ui, "Play it", "", WAYS, label, &mut way);
        if way != before {
            *play = match way {
                Way::Once => Play::Once,
                Way::Times => Play::Times(2),
                Way::WhileHeld => Play::WhileHeld,
                Way::Toggle => Play::Toggle,
                Way::Sequence => Play::Sequence,
            };
        }
        if let Play::Times(times) = play {
            let name = ui.label("How often");
            ui.add(egui::DragValue::new(times).range(2..=999).suffix(" times")).labelled_by(name.id);
            ui.end_row();
        }
    });
    if !macros.contains(name) {
        ui.add_space(6.0);
        warning(ui, "This macro is not there any more, so the button does nothing.");
    }
    ui.add_space(6.0);
    note(ui, "The PC plays macros, so synapse-rs has to run for this.");
}

fn profile_of(ui: &mut Ui, profiles: &[String], switch: &mut Switch) {
    let text = match &*switch {
        Switch::Next => "The next one",
        Switch::Previous => "The previous one",
        Switch::To(name) => name,
    };
    let list = egui::ComboBox::from_id_salt("switch").width(200.0).selected_text(text.to_owned());
    let list = list.show_ui(ui, |ui| {
        ui.selectable_value(switch, Switch::Next, "The next one");
        ui.selectable_value(switch, Switch::Previous, "The previous one");
        for name in profiles {
            ui.selectable_value(switch, Switch::To(name.clone()), name);
        }
    });
    list.response.accessible_name("Profile to go to");
}

fn sensitivity(ui: &mut Ui, model: &MouseModel, profile: &mut MouseProfile, status: Option<&status::Mouse>) {
    section(ui, "Steps of the sensitivity");
    let MouseProfile { dpi: steps, stage, .. } = profile;
    let mut gone = None;
    let is_only = steps.len() == 1;
    for (index, dpi) in steps.iter_mut().enumerate() {
        let number = index as u8 + 1;
        ui.horizontal(|ui| {
            let name = format!("Start with step {number}");
            ui.radio_value(stage, number, "").on_hover_text("The one to start with").accessible_name(name);
            dpi_slider(ui, model, dpi, &format!("Step {number}"));
            if !is_only && widgets::remove(ui, &format!("step {number}")) {
                gone = Some(index);
            }
        });
        ui.add_space(3.0);
    }
    if let Some(gone) = gone {
        steps.remove(gone);
        if usize::from(*stage) > gone + 1 || usize::from(*stage) > steps.len() {
            *stage -= 1;
        }
    }
    if steps.len() < model.stages && ui.button("Add a step").clicked() {
        let last = steps.last().copied().unwrap_or(400);
        steps.push(model.fit_dpi(last.saturating_mul(2)));
    }
    ui.add_space(6.0);
    if let Some(dpi) = status.and_then(|status| status.dpi) {
        note(ui, &format!("The mouse is at {dpi} DPI now. The more, the faster the pointer."));
    } else {
        note(ui, "The more DPI, the faster the pointer.");
    }

    section(ui, "Reports to the PC");
    let rates: Vec<(u16, String)> = model.polling.iter().map(|rate| (*rate, format!("{rate} Hz"))).collect();
    widgets::row(ui, &rates, &mut profile.polling);
    ui.add_space(4.0);
    note(ui, "How often the mouse says where it is. Less often makes its battery last longer.");
}

fn lift(ui: &mut Ui, lift: &mut Lift) {
    section(ui, "When you lift the mouse");
    list(ui, "Height", Lift::ALL, Lift::label, lift);
    ui.add_space(4.0);
    note(
        ui,
        "How far you have to lift it until the pointer stops, for all profiles. The mouse adapts to its surface by \
         itself.",
    );
}

fn power(ui: &mut Ui, mouse: &mut synapse_rs::settings::Mouse, status: Option<&status::Mouse>) {
    section(ui, "Battery");
    match status.and_then(|status| Some((status, status.battery?))) {
        Some((status, level)) => {
            let color = if status.is_low { ui.visuals().warn_fg_color } else { widgets::accent(ui) };
            let text = if status.is_charging { format!("{level} %, charging") } else { format!("{level} %") };
            let bar = egui::ProgressBar::new(f32::from(level) / 100.0).fill(color.gamma_multiply(0.6)).text(text);
            ui.add_sized(Vec2::new(300.0, 24.0), bar);
        }
        None => note(ui, "It shows here while synapse-rs runs and the mouse is awake."),
    }
    ui.add_space(12.0);
    grid("power").show(ui, |ui| {
        let hint = "Below this, the icon next to the clock warns you and the mouse saves power";
        let name = ui.label("Low below").on_hover_text(hint);
        ui.add(Slider::new(&mut mouse.low_battery, 0..=50).suffix(" %")).labelled_by(name.id).on_hover_text(hint);
        ui.end_row();
        let hint = "How long the mouse waits after the last movement until it sleeps. Any movement wakes it.";
        let name = ui.label("Sleeps after").on_hover_text(hint);
        ui.add(Slider::new(&mut mouse.sleep_after, 1..=15).suffix(" min")).labelled_by(name.id).on_hover_text(hint);
        ui.end_row();
    });
    ui.add_space(6.0);
    note(ui, "These count for all profiles.");
}

/// How the mouse is doing, in a few words.
fn describe(status: Option<&status::Mouse>, is_connected: bool) -> String {
    let Some(status) = status.filter(|_| is_connected) else {
        return if is_connected { String::new() } else { "Its receiver is not plugged in.".into() };
    };
    if !status.problem.is_empty() {
        return format!("{}.", status.problem);
    }
    let battery = status.battery.map(|level| {
        if status.is_charging { format!("Battery {level} %, charging") } else { format!("Battery {level} %") }
    });
    let dpi = status.dpi.filter(|_| status.is_awake).map(|dpi| format!("{dpi} DPI"));
    let sleeps = (!status.is_awake).then(|| "asleep".to_owned());
    let profile = (!status.profile.is_empty()).then(|| format!("profile \"{}\"", status.profile));
    battery.into_iter().chain(dpi).chain(profile).chain(sleeps).collect::<Vec<_>>().join("  ·  ")
}

/// Hears which button was pressed.
struct Ear {
    listener: Option<Listener>,
    /// The number of the last button that needs this PC, whether that was with Hypershift, and when.
    heard: Arc<Mutex<Option<(usize, bool, Instant)>>>,
    next_try: Instant,
}

/// How long a button is lit after it was pressed.
const LIT: Duration = Duration::from_millis(600);

impl Ear {
    fn listen(&mut self, ui: &Ui, model: &'static MouseModel, is_connected: bool) {
        if !is_connected || self.listener.as_ref().is_some_and(Listener::is_running) || Instant::now() < self.next_try {
            return;
        }
        self.next_try = Instant::now() + Duration::from_secs(3);
        let Some(path) = hid::find(RAZER, model.product, model.media_keys).into_iter().next() else { return };
        let (heard, window) = (self.heard.clone(), ui.ctx().clone());
        self.listener = Listener::start(&path, move |layout, report| {
            let pressed = report.map(|report| layout.pressed(report)).unwrap_or_default();
            let found = pressed.into_iter().find_map(|code| button_of(model, code));
            if let Some((button, hypershift)) = found
                && let Some(index) = model.buttons.iter().position(|one| one.id == button.id)
                && let Ok(mut heard) = heard.lock()
            {
                *heard = Some((index, hypershift, Instant::now()));
                window.request_repaint();
            }
        })
        .ok();
    }

    /// The button that was pressed a moment ago, and whether that was with Hypershift. Clicks that are not for the PC
    /// only are known while the pointer is on this window. All of them would light up the left button.
    fn heard(&self, ui: &Ui, actions: &[Action]) -> Option<(usize, bool)> {
        let click = ui.input(|input| {
            let buttons = [
                (PointerButton::Secondary, Click::Right),
                (PointerButton::Middle, Click::Wheel),
                (PointerButton::Extra1, Click::Back),
                (PointerButton::Extra2, Click::Forward),
            ];
            buttons.into_iter().find(|(button, _)| input.pointer.button_pressed(*button)).map(|(_, click)| click)
        });
        let mut heard = self.heard.lock().ok()?;
        if let Some(click) = click
            && let Some(index) = actions.iter().position(|action| *action == Action::Click(click))
        {
            *heard = Some((index, false, Instant::now()));
        }
        let (index, hypershift, at) = (*heard)?;
        if at.elapsed() >= LIT {
            return None;
        }
        ui.ctx().request_repaint_after(LIT.saturating_sub(at.elapsed()));
        Some((index, hypershift))
    }
}
