//! The parts that the window is made of.

use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use eframe::egui::{
    self, Color32, Popup, PopupCloseBehavior, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use synapse_rs::foreground;
use synapse_rs::keys::Keys;
use synapse_rs::settings::{Level, Part, Profile, current};

use crate::record::KeyCatcher;

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(12.0);
    ui.heading(title);
    ui.add_space(6.0);
}

/// Two columns: names and what belongs to them.
pub fn grid(name: &str) -> egui::Grid {
    egui::Grid::new(name.to_owned()).num_columns(2).spacing([12.0, 9.0])
}

/// The colour of what is chosen.
pub fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(76, 201, 104) } else { Color32::from_rgb(26, 138, 62) }
}

/// Gives the window its colours.
pub fn dress(ctx: &egui::Context) {
    for (theme, fill, line) in [
        (egui::Theme::Dark, Color32::from_rgb(28, 98, 50), Color32::from_rgb(196, 245, 206)),
        (egui::Theme::Light, Color32::from_rgb(168, 226, 182), Color32::from_rgb(14, 74, 34)),
    ] {
        ctx.style_mut_of(theme, |style| {
            style.visuals.selection.bg_fill = fill;
            style.visuals.selection.stroke = Stroke::new(1.0, line);
        });
    }
}

/// The space around the text in a field. The one that fields have in a menu is too small for them.
pub const FIELD: egui::Margin = egui::Margin::symmetric(8, 4);

/// Shows that a button opens a list.
pub fn paint_arrow(ui: &Ui, button: &Response) {
    let at = button.rect.right_center() - Vec2::new(14.0, 0.0);
    let points = [Vec2::new(-5.0, -3.0), Vec2::new(5.0, -3.0), Vec2::new(0.0, 4.0)].map(|corner| at + corner);
    let color = ui.style().interact(button).fg_stroke.color;
    ui.painter().add(egui::Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
}

/// Paints the place of something to choose with a click. The caller paints what is in it.
pub fn paint_choice(ui: &Ui, rect: Rect, response: &Response, name: &str, selected: bool) {
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, name));
    let visuals = ui.visuals();
    if selected {
        let line = Stroke::new(1.5, accent(ui));
        ui.painter().rect(rect, 8.0, visuals.selection.bg_fill.gamma_multiply(0.35), line, StrokeKind::Inside);
    } else {
        let is_near = response.hovered() || response.has_focus();
        let fill = if is_near { visuals.widgets.hovered.weak_bg_fill } else { visuals.faint_bg_color };
        ui.painter().rect(rect, 8.0, fill, visuals.widgets.noninteractive.bg_stroke, StrokeKind::Inside);
    }
}

/// Buttons side by side, of which one is chosen.
pub fn row<T: Copy + PartialEq, L: AsRef<str>>(ui: &mut Ui, all: &[(T, L)], value: &mut T) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let count = all.len() as f32;
        let width = (ui.available_width() - 6.0 * (count - 1.0)) / count;
        for (choice, label) in all {
            let button = egui::Button::selectable(value == choice, label.as_ref()).min_size(Vec2::new(width, 28.0));
            if ui.add(button).clicked() {
                *value = *choice;
            }
        }
    });
}

/// A list to choose from.
pub fn list<T: Copy + PartialEq>(ui: &mut Ui, name: &str, all: &[T], label: fn(T) -> &'static str, value: &mut T) {
    let list = egui::ComboBox::from_id_salt(name).width(200.0).height(420.0).selected_text(label(*value));
    let list = list.show_ui(ui, |ui| {
        for choice in all {
            ui.selectable_value(value, *choice, label(*choice));
        }
    });
    list.response.accessible_name(name);
}

/// The same for names that people gave.
pub fn names(ui: &mut Ui, name: &str, all: &[String], value: &mut String) {
    let text = if value.is_empty() { "Choose one" } else { value.as_str() };
    let list = egui::ComboBox::from_id_salt(name).width(200.0).height(420.0).selected_text(text);
    let list = list.show_ui(ui, |ui| {
        for choice in all {
            ui.selectable_value(value, choice.clone(), choice);
        }
    });
    list.response.accessible_name(name);
}

/// The same for outputs or microphones. There need not be one.
pub fn sound_parts(ui: &mut Ui, name: &str, all: &[&Part], value: &mut Option<Part>) {
    let text = value.as_ref().map_or_else(|| "None".to_owned(), |part| part.name.clone());
    let list = egui::ComboBox::from_id_salt(name).width(218.0).height(420.0).truncate().selected_text(&text);
    let list = list.show_ui(ui, |ui| {
        ui.selectable_value(value, None, "None");
        for part in all {
            let is_chosen = value.as_ref().is_some_and(|value| value.id == part.id);
            if ui.selectable_label(is_chosen, &part.name).clicked() {
                *value = Some((*part).clone());
            }
        }
    });
    list.response.accessible_name(name).on_hover_text(text);
}

/// A name and a list to choose from.
pub fn choices<T: Copy + PartialEq>(
    ui: &mut Ui,
    name: &str,
    hint: &str,
    all: &[T],
    label: fn(T) -> &'static str,
    value: &mut T,
) {
    ui.label(name).on_hover_text(hint);
    list(ui, name, all, label, value);
    ui.end_row();
}

/// Something that can be switched on, and how strong it is.
pub fn level(ui: &mut Ui, name: &str, hint: &str, value: &mut Level) {
    let switch = ui.checkbox(&mut value.on, name).on_hover_text(hint);
    let slider = egui::Slider::new(&mut value.level, 0..=100).suffix(" %");
    ui.add_enabled(value.on, slider).labelled_by(switch.id).on_hover_text(hint);
    ui.end_row();
}

pub fn warning(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(ui.visuals().warn_fg_color)).wrap());
}

/// Text that explains something, over as many lines as it takes.
pub fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
}

/// What is on a small button.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Cross,
    Up,
    Down,
}

/// A small button with a drawing. The name is for its hint.
pub fn small(ui: &mut Ui, sign: Sign, name: &str, enabled: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let visuals = ui.style().interact(&response);
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
    }
    let color = visuals.text_color().gamma_multiply(if enabled { 1.0 } else { 0.25 });
    let (sign_rect, line) = (rect.shrink(6.0), Stroke::new(1.5, color));
    let (left, right) = (sign_rect.left(), sign_rect.right());
    let (high, low) = (rect.center().y - 2.5, rect.center().y + 2.5);
    match sign {
        Sign::Cross => {
            ui.painter().line_segment([sign_rect.left_top(), sign_rect.right_bottom()], line);
            ui.painter().line_segment([sign_rect.right_top(), sign_rect.left_bottom()], line);
        }
        Sign::Up | Sign::Down => {
            let (ends, tip) = if sign == Sign::Up { (low, high) } else { (high, low) };
            let points = [(left, ends), (rect.center().x, tip), (right, ends)];
            ui.painter().line(points.map(Pos2::from).to_vec(), line);
        }
    }
    response.on_hover_text(name).clicked() && enabled
}

/// A small button that takes something away.
pub fn remove(ui: &mut Ui, what: &str) -> bool {
    small(ui, Sign::Cross, &format!("Remove {what}"), true)
}

/// What people press at the moment, and a way out. Returns the keys once that is all, or `None` in them when somebody
/// does not want to go on.
pub fn catch(ui: &mut Ui, catcher: &mut KeyCatcher) -> Option<Option<Keys>> {
    let (keys, is_done) = catcher.keys();
    let so_far = if keys == Keys::default() { "Press the keys".into() } else { keys.label() };
    let is_over = ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{so_far}...")).size(17.0).color(accent(ui)));
        ui.button("Cancel").clicked()
    });
    if is_over.inner { Some(None) } else { is_done.then_some(Some(keys)) }
}

/// A button with a list of the programs that are open now, and a place to type the name of another one.
#[derive(Default)]
pub struct ProgramMenu {
    open: Vec<String>,
    typed: String,
}

impl ProgramMenu {
    /// Returns the program that somebody chose.
    pub fn show(&mut self, ui: &mut Ui, label: &str) -> Option<String> {
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let (button, chosen) = MenuButton::new(label).config(config).ui(ui, |ui| {
            if self.open.is_empty() {
                self.open = foreground::programs();
            }
            let mut chosen = self.open.iter().find(|program| ui.button(program.as_str()).clicked()).cloned();
            ui.separator();
            ui.horizontal(|ui| {
                let field = egui::TextEdit::singleline(&mut self.typed).desired_width(130.0);
                let field = ui.add(field.hint_text("game.exe").margin(FIELD)).accessible_name("Name of the program");
                let is_done = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if (ui.button("Add").clicked() || is_done) && !self.typed.trim().is_empty() {
                    chosen = Some(std::mem::take(&mut self.typed).trim().to_owned());
                }
            });
            if chosen.is_some() {
                ui.close();
            }
            chosen
        });
        if !Popup::is_id_open(ui.ctx(), Popup::default_response_id(&button)) {
            // The next time, others may be open.
            self.open.clear();
        }
        chosen.and_then(|chosen| chosen.inner)
    }
}

/// The row with the profiles of a device.
#[derive(Default)]
pub struct ProfileRow {
    /// The new name, while it is typed.
    name: Option<String>,
    programs: ProgramMenu,
}

impl ProfileRow {
    /// Shows the profiles and lets people choose, add, rename and delete them. New ones are like the usual one. When one
    /// gets another name, both names come back.
    pub fn show<P: Profile>(
        &mut self,
        ui: &mut Ui,
        profiles: &mut Vec<P>,
        chosen: &mut String,
        usual: &P,
    ) -> Option<(String, String)> {
        let mut index = current(profiles, chosen, "");
        let mut renamed = None;
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            ui.label("Profile");
            if self.name.is_some() {
                renamed = self.rename(ui, profiles, index);
            } else {
                let list =
                    egui::ComboBox::from_id_salt("profile").width(200.0).selected_text(&**profiles[index].name());
                let list = list.show_ui(ui, |ui| {
                    for (number, profile) in profiles.iter_mut().enumerate() {
                        ui.selectable_value(&mut index, number, &**profile.name());
                    }
                });
                list.response.accessible_name("Profile");
                self.menu(ui, profiles, &mut index, usual);
            }
            ui.add_space(12.0);
            self.links(ui, profiles, index);
        });
        chosen.clone_from(profiles[index].name());
        renamed
    }

    fn rename<P: Profile>(&mut self, ui: &mut Ui, profiles: &mut [P], index: usize) -> Option<(String, String)> {
        let name = self.name.as_mut()?;
        let field = ui.add(egui::TextEdit::singleline(name).desired_width(200.0).char_limit(40));
        let field = field.accessible_name("New name of the profile");
        if !field.lost_focus() {
            field.request_focus();
            return None;
        }
        let new = self.name.take()?.trim().to_owned();
        let is_free = !new.is_empty() && !profiles.iter().any(|profile| profile.is_called(&new));
        if !is_free || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            return None;
        }
        let old = std::mem::replace(profiles[index].name(), new.clone());
        Some((old, new))
    }

    fn menu<P: Profile>(&mut self, ui: &mut Ui, profiles: &mut Vec<P>, index: &mut usize, usual: &P) {
        /// Adds a profile with a name like this one, and returns its number.
        fn add<P: Profile>(profiles: &mut Vec<P>, mut profile: P, name: &str) -> usize {
            *profile.name() = free_name(name, |name| profiles.iter().any(|other| other.is_called(name)));
            profile.programs_mut().clear();
            profiles.push(profile);
            profiles.len() - 1
        }
        ui.menu_button("Change", |ui| {
            if ui.button("New profile").clicked() {
                *index = add(profiles, usual.clone(), "Profile");
                self.name = Some(profiles[*index].name().clone());
            } else if ui.button("Copy this profile").clicked() {
                let mut copy = profiles[*index].clone();
                let name = copy.name().clone();
                *index = add(profiles, copy, &name);
            } else if ui.button("Rename").clicked() {
                self.name = Some(profiles[*index].name().clone());
            } else if ui.add_enabled(profiles.len() > 1, egui::Button::new("Delete")).clicked() {
                profiles.remove(*index);
                *index = index.saturating_sub(1);
            }
        });
    }

    /// The programs with which a profile counts by itself.
    fn links<P: Profile>(&mut self, ui: &mut Ui, profiles: &mut [P], index: usize) {
        let hint = "While one of these programs is in front, this profile is used, whichever one is chosen.";
        ui.label("Linked programs").on_hover_text(hint);
        let mut gone = None;
        for program in profiles[index].programs() {
            ui.label(program.as_str());
            if remove(ui, program) {
                gone = Some(program.clone());
            }
        }
        if let Some(gone) = gone {
            profiles[index].programs_mut().retain(|program| *program != gone);
        }
        if let Some(program) = self.programs.show(ui, "Add a program") {
            // One program cannot have two profiles.
            for profile in profiles.iter_mut() {
                profile.programs_mut().retain(|other| !other.eq_ignore_ascii_case(&program));
            }
            profiles[index].programs_mut().push(program);
        }
    }
}

/// The name itself, or with a number that is not taken yet.
pub fn free_name(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let numbered = (2..).map(|number| format!("{name} {number}"));
    std::iter::once(name.to_owned()).chain(numbered).find(|name| !is_taken(name)).unwrap_or_default()
}
