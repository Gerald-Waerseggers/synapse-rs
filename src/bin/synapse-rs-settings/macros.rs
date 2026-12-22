//! The page with the macros.

use std::time::Instant;

use eframe::egui::{self, DragValue, RichText, ScrollArea, Sense, TextEdit, Ui, Vec2};
use synapse_rs::action::{Action, Click};
use synapse_rs::devices::MICE;
use synapse_rs::keys::Keys;
use synapse_rs::macros::{Direction, Macro, Step};
use synapse_rs::settings::Settings;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::record::{Heard, KeyCatcher, Recorder};
use crate::widgets::{self, Sign, free_name, note, section};

/// What happens to the time between two steps while they are recorded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pauses {
    AsTheyAre,
    Same,
    None,
}

pub struct Page {
    chosen: usize,
    /// The new name, while it is typed.
    name: Option<String>,
    /// The step after which the next one comes.
    step: Option<usize>,
    pauses: Pauses,
    /// For [`Pauses::Same`], in milliseconds.
    pause: u32,
    /// Whether to record where the pointer is when somebody clicks.
    places: bool,
    recorder: Option<Recorder>,
    last: Option<Instant>,
    catcher: Option<KeyCatcher>,
    /// Why neither of them works.
    problem: String,
}

impl Page {
    pub fn new() -> Self {
        Self {
            chosen: 0,
            name: None,
            step: None,
            pauses: Pauses::AsTheyAre,
            pause: 20,
            places: false,
            recorder: None,
            last: None,
            catcher: None,
            problem: String::new(),
        }
    }

    /// Lets go of the keyboard, for when something else is shown.
    pub fn rest(&mut self) {
        (self.recorder, self.catcher) = (None, None);
    }

    pub fn show(&mut self, ui: &mut Ui, settings: &mut Settings) {
        egui::Panel::left("settings").resizable(false).exact_size(344.0).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.all(ui, settings));
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let Some(chosen) = settings.macros.get(self.chosen) else {
                self.rest();
                ui.centered_and_justified(|ui| ui.weak("A macro plays keys, clicks and pauses with one button."));
                return;
            };
            let users = users(settings, &chosen.name);
            self.one(ui, &mut settings.macros[self.chosen], &users);
        });
    }

    /// The list of all macros.
    fn all(&mut self, ui: &mut Ui, settings: &mut Settings) {
        section(ui, "Macros");
        let mut chosen = self.chosen;
        for (index, one) in settings.macros.iter().enumerate() {
            let size = Vec2::new(ui.available_width(), 34.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            widgets::paint_choice(ui, rect, &response, &one.name, index == self.chosen);
            let painter = ui.painter().with_clip_rect(rect.shrink(4.0));
            let (font, color) = (egui::FontId::proportional(14.0), ui.visuals().strong_text_color());
            let at = rect.left_center() + Vec2::new(12.0, 0.0);
            painter.text(at, egui::Align2::LEFT_CENTER, &one.name, font, color);
            let steps = format!("{} steps", one.steps.len());
            let (font, color) = (egui::FontId::proportional(12.0), ui.visuals().weak_text_color());
            painter.text(rect.right_center() - Vec2::new(12.0, 0.0), egui::Align2::RIGHT_CENTER, steps, font, color);
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                chosen = index;
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let is_taken = |name: &str| settings.macros.iter().any(|one| one.name == name);
            if ui.button("New macro").clicked() {
                let name = free_name("Macro", is_taken);
                settings.macros.push(Macro { name: name.clone(), steps: Vec::new() });
                chosen = settings.macros.len() - 1;
                self.name = Some(name);
            }
            let is_there = self.chosen < settings.macros.len();
            if ui.add_enabled(is_there, egui::Button::new("Copy")).clicked() {
                let mut copy = settings.macros[self.chosen].clone();
                copy.name = free_name(&copy.name, |name| settings.macros.iter().any(|one| one.name == name));
                settings.macros.push(copy);
                chosen = settings.macros.len() - 1;
            }
            if ui.add_enabled(is_there, egui::Button::new("Rename")).clicked() {
                self.name = Some(settings.macros[self.chosen].name.clone());
            }
            if ui.add_enabled(is_there, egui::Button::new("Delete")).clicked() {
                settings.macros.remove(self.chosen);
                chosen = self.chosen.saturating_sub(1);
                (self.name, self.step) = (None, None);
                self.rest();
            }
        });
        if chosen != self.chosen {
            (self.chosen, self.step) = (chosen, None);
            self.rest();
        }
        self.rename(ui, settings);

        section(ui, "Recording");
        let all = [(Pauses::AsTheyAre, "As they are"), (Pauses::Same, "All the same"), (Pauses::None, "None")];
        ui.label("Pauses between the steps");
        widgets::row(ui, &all, &mut self.pauses);
        if self.pauses == Pauses::Same {
            ui.add_space(4.0);
            ui.add(DragValue::new(&mut self.pause).range(1..=10_000).suffix(" ms"))
                .accessible_name("Length of a pause");
        }
        ui.add_space(6.0);
        ui.checkbox(&mut self.places, "Click where I clicked").on_hover_text(
            "Moves the pointer to the same place on the screen before each click. Otherwise it clicks wherever it is.",
        );
        ui.add_space(8.0);
        note(
            ui,
            "Keys are recorded in all windows. Clicks are only recorded outside of this one, so that you can stop with \
             the button.",
        );
    }

    fn rename(&mut self, ui: &mut Ui, settings: &mut Settings) {
        let Some(name) = &mut self.name else { return };
        ui.add_space(6.0);
        let is_done = ui.horizontal(|ui| {
            let label = ui.label("Name");
            let field = ui.add(TextEdit::singleline(name).desired_width(200.0).char_limit(40)).labelled_by(label.id);
            if !field.lost_focus() {
                field.request_focus();
            }
            field.lost_focus()
        });
        if !is_done.inner {
            return;
        }
        let new = self.name.take().unwrap_or_default().trim().to_owned();
        let is_free = !new.is_empty() && !settings.macros.iter().any(|one| one.name == new);
        let Some(one) = settings.macros.get_mut(self.chosen).filter(|_| is_free) else { return };
        let old = std::mem::replace(&mut one.name, new.clone());
        // The buttons that play it go by its name.
        let profiles = settings.mice.values_mut().flat_map(|mouse| &mut mouse.profiles);
        let layers = profiles.flat_map(|profile| [&mut profile.buttons, &mut profile.hypershift]);
        for action in layers.flat_map(|layer| layer.values_mut()) {
            if let Action::Macro { name, .. } = action
                && *name == old
            {
                name.clone_from(&new);
            }
        }
    }

    /// The steps of the chosen macro.
    fn one(&mut self, ui: &mut Ui, one: &mut Macro, users: &[String]) {
        section(ui, &one.name);
        if users.is_empty() {
            note(ui, "No button plays it yet. Choose it for one on the page of the mouse.");
        } else {
            note(ui, &format!("Played by: {}", users.join(", ")));
        }
        ui.add_space(8.0);
        self.record(ui, one);
        if !self.problem.is_empty() {
            widgets::warning(ui, &format!("{}.", self.problem));
        }
        ui.add_space(8.0);
        self.add(ui, one);
        ui.add_space(8.0);
        ui.separator();

        if one.steps.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.weak("It has no steps yet. Record some, or add them one by one."));
            return;
        }
        let (mut gone, mut swap) = (None, None);
        let count = one.steps.len();
        let height = 26.0;
        let is_recording = self.recorder.is_some();
        ScrollArea::vertical().auto_shrink(false).stick_to_bottom(is_recording).show_rows(
            ui,
            height,
            count,
            |ui, rows| {
                for index in rows {
                    let step = &mut one.steps[index];
                    ui.horizontal(|ui| {
                        ui.set_height(height);
                        let is_chosen = self.step == Some(index);
                        if label(ui, &describe(step), is_chosen) {
                            self.step = (!is_chosen).then_some(index);
                        }
                        edit(ui, step);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_space(6.0);
                            if widgets::remove(ui, "this step") {
                                gone = Some(index);
                            }
                            if widgets::small(ui, Sign::Down, "Later", index + 1 < count) {
                                swap = Some((index, index + 1));
                            }
                            if widgets::small(ui, Sign::Up, "Earlier", index > 0) {
                                swap = Some((index, index - 1));
                            }
                        });
                    });
                }
            },
        );
        if let Some((from, to)) = swap {
            one.steps.swap(from, to);
            self.step = self.step.map(|step| if step == from { to } else { step });
        }
        if let Some(gone) = gone {
            one.steps.remove(gone);
            self.step = self.step.filter(|step| *step != gone).map(|step| if step > gone { step - 1 } else { step });
        }
    }

    fn record(&mut self, ui: &mut Ui, one: &mut Macro) {
        ui.horizontal(|ui| {
            let Some(recorder) = &self.recorder else {
                let label = if one.steps.is_empty() { "Record" } else { "Record more" };
                if ui.add(egui::Button::new(RichText::new(label).strong()).min_size(Vec2::new(110.0, 28.0))).clicked() {
                    (self.last, self.catcher, self.problem) = (None, None, String::new());
                    match Recorder::start(ui.ctx().clone(), false) {
                        Ok(recorder) => self.recorder = Some(recorder),
                        Err(problem) => self.problem = problem,
                    }
                }
                if ui.add_enabled(!one.steps.is_empty(), egui::Button::new("Remove all steps")).clicked() {
                    one.steps.clear();
                    self.step = None;
                }
                return;
            };
            let heard: Vec<Heard> = recorder.heard.try_iter().collect();
            let steps = heard.into_iter().flat_map(|heard| self.steps_of(heard)).collect::<Vec<_>>();
            self.insert(one, steps);
            let button = egui::Button::new(RichText::new("Stop").strong()).min_size(Vec2::new(110.0, 28.0));
            if ui.add(button).clicked() {
                self.recorder = None;
            }
            ui.colored_label(ui.visuals().warn_fg_color, "Recording what you press and click...");
        });
    }

    /// What was heard, with the pause before it.
    fn steps_of(&mut self, heard: Heard) -> Vec<Step> {
        let since = self.last.replace(heard.at).map(|last| heard.at.saturating_duration_since(last).as_millis() as u32);
        let pause = since.and_then(|since| match self.pauses {
            Pauses::AsTheyAre => Some(since).filter(|since| *since > 0),
            Pauses::Same => Some(self.pause),
            Pauses::None => None,
        });
        let is_press = matches!(heard.step, Step::Click(_, Direction::Down));
        let place = heard.place.filter(|_| self.places && is_press).map(|(x, y)| Step::Move(x, y));
        pause.map(Step::Wait).into_iter().chain(place).chain([heard.step]).collect()
    }

    /// Adds steps after the chosen one, or at the end.
    fn insert(&mut self, one: &mut Macro, steps: Vec<Step>) {
        let at = self.step.map_or(one.steps.len(), |step| (step + 1).min(one.steps.len()));
        let count = steps.len();
        one.steps.splice(at..at, steps);
        if count > 0 && self.step.is_some() {
            self.step = Some(at + count - 1);
        }
    }

    fn add(&mut self, ui: &mut Ui, one: &mut Macro) {
        if let Some(catcher) = &mut self.catcher {
            if let Some(keys) = widgets::catch(ui, catcher) {
                self.catcher = None;
                self.insert(one, strokes(keys.unwrap_or_default()));
            }
            return;
        }
        ui.add_enabled_ui(self.recorder.is_none(), |ui| {
            ui.horizontal(|ui| {
                ui.label("Add");
                if ui.button("Keys").clicked() {
                    match KeyCatcher::start(ui.ctx().clone()) {
                        Ok(catcher) => self.catcher = Some(catcher),
                        Err(problem) => self.problem = problem,
                    }
                }
                let mut steps = Vec::new();
                ui.menu_button("Click", |ui| {
                    for click in Click::ALL.iter().filter(|click| **click != Click::Double) {
                        if ui.button(click.label()).clicked() {
                            steps.push(Step::Click(*click, Direction::Down));
                            if !is_scroll(*click) {
                                steps.push(Step::Click(*click, Direction::Up));
                            }
                        }
                    }
                });
                if ui.button("Pause").clicked() {
                    steps.push(Step::Wait(50));
                }
                if ui.button("Text").clicked() {
                    steps.push(Step::Text(String::new()));
                }
                if ui.button("Place of the pointer").clicked() {
                    let mut place = POINT::default();
                    _ = unsafe { GetCursorPos(&mut place) };
                    steps.push(Step::Move(place.x, place.y));
                }
                self.insert(one, steps);
            });
        });
    }
}

/// Which buttons play a macro.
fn users(settings: &Settings, name: &str) -> Vec<String> {
    let mut users = Vec::new();
    for model in MICE {
        for profile in settings.mice.get(model.id).iter().flat_map(|mouse| &mouse.profiles) {
            for (layer, also) in [(&profile.buttons, ""), (&profile.hypershift, " with Hypershift")] {
                for (id, action) in layer {
                    if matches!(action, Action::Macro { name: other, .. } if other == name)
                        && let Some(button) = model.button(id)
                    {
                        users.push(format!("{}{also} in \"{}\"", button.name, profile.name));
                    }
                }
            }
        }
    }
    users
}

/// Presses keys one after the other, and lets go of them the other way round.
fn strokes(keys: Keys) -> Vec<Step> {
    let down = keys.each().map(|key| Step::Key(key, Direction::Down));
    let up: Vec<Step> = keys.each().map(|key| Step::Key(key, Direction::Up)).collect();
    down.chain(up.into_iter().rev()).collect()
}

fn is_scroll(click: Click) -> bool {
    matches!(click, Click::ScrollUp | Click::ScrollDown | Click::ScrollLeft | Click::ScrollRight)
}

/// The name of a step, which can be clicked on. The next one that is added comes after it.
fn label(ui: &mut Ui, text: &str, is_chosen: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(200.0, 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_chosen, text));
    let visuals = ui.style().interact_selectable(&response, is_chosen);
    if is_chosen || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
    }
    let (at, font) = (rect.left_center() + Vec2::new(8.0, 0.0), egui::FontId::proportional(14.0));
    ui.painter().text(at, egui::Align2::LEFT_CENTER, text, font, visuals.text_color());
    response.on_hover_text("Click it to add the next step after this one").clicked()
}

fn describe(step: &Step) -> String {
    let verb = |direction: &Direction| if *direction == Direction::Down { "Press" } else { "Release" };
    match step {
        Step::Key(key, direction) => format!("{}  {}", verb(direction), key.label()),
        Step::Click(click, _) if is_scroll(*click) => click.label().into(),
        Step::Click(click, direction) => {
            let button = match click {
                Click::Left => "left button",
                Click::Right => "right button",
                Click::Wheel => "wheel button",
                Click::Back => "back button",
                Click::Forward => "forward button",
                other => other.label(),
            };
            format!("{} the {button}", verb(direction))
        }
        Step::Wait(_) => "Wait".into(),
        Step::Text(_) => "Type".into(),
        Step::Move(..) => "Go to".into(),
    }
}

fn edit(ui: &mut Ui, step: &mut Step) {
    match step {
        Step::Wait(time) => {
            ui.add(DragValue::new(time).range(1..=600_000).suffix(" ms")).accessible_name("Length of the pause");
        }
        Step::Text(text) => _ = ui.add(TextEdit::singleline(text).desired_width(220.0)).accessible_name("Text to type"),
        Step::Move(x, y) => {
            ui.add(DragValue::new(x).prefix("x ")).accessible_name("Pixels from the left");
            ui.add(DragValue::new(y).prefix("y ")).accessible_name("Pixels from the top");
        }
        Step::Key(..) | Step::Click(..) => {}
    }
}
