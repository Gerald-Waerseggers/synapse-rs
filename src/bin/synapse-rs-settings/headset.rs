//! The page of a headset.

use std::collections::BTreeMap;

use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use eframe::egui::{self, PopupCloseBehavior, RichText, ScrollArea, Slider, TextEdit, Ui};
use synapse_rs::audio::Kind;
use synapse_rs::devices::HeadsetModel;
use synapse_rs::settings::{
    HeadsetProfile, Microphone, Settings, Sound, SoundEqualizer, Surround, VoiceEqualizer, current,
};
use synapse_rs::{status, thx};

use crate::equalizer;
use crate::watcher::{Seen, Watcher, part_of};
use crate::widgets::{self, ProfileRow, ProgramMenu, grid, level, note, section, warning};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Sound,
    Microphone,
}

pub struct Page {
    part: Part,
    profiles: ProfileRow,
    programs: ProgramMenu,
    /// What the modes are searched for.
    search: String,
}

impl Page {
    pub fn new() -> Self {
        Self {
            part: Part::Sound,
            profiles: ProfileRow::default(),
            programs: ProgramMenu::default(),
            search: String::new(),
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        model: &'static HeadsetModel,
        settings: &mut Settings,
        status: Option<&status::Headset>,
        watcher: &Watcher,
        seen: &Seen,
    ) {
        let headset = settings.headsets.entry(model.id.into()).or_default();
        egui::Panel::top("profile").show(ui, |ui| {
            ui.add_space(5.0);
            self.profiles.show(ui, &mut headset.profiles, &mut headset.profile);
            ui.add_space(5.0);
        });
        let index = current(&headset.profiles, &headset.profile, "");
        let profile = &mut headset.profiles[index];

        egui::Panel::left("settings").resizable(false).exact_size(344.0).show(ui, |ui| {
            ui.add_space(8.0);
            widgets::row(ui, &[(Part::Sound, "Sound"), (Part::Microphone, "Microphone")], &mut self.part);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.part {
                Part::Sound => {
                    self.surround(ui, &mut profile.surround, &seen.modes);
                    effects(ui, &mut profile.sound);
                    volumes(ui, model, watcher, seen);
                }
                Part::Microphone => microphone(ui, model, profile, watcher, seen),
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let is_connected = seen.connected.contains(&model.id);
            ui.label(RichText::new(describe(status, is_connected, &seen.modes)).weak());
            let problems = status.map(|status| match self.part {
                Part::Sound => [&status.sound_problem, ""],
                Part::Microphone => [&*status.microphone_problem, &status.sidetone_problem],
            });
            for problem in problems.into_iter().flatten().filter(|problem| !problem.is_empty()) {
                warning(ui, &format!("{problem}."));
            }
            match self.part {
                Part::Sound => sound_equalizer(ui, &mut profile.sound),
                Part::Microphone => voice_equalizer(ui, &mut profile.microphone),
            }
        });
    }

    fn surround(&mut self, ui: &mut Ui, surround: &mut Surround, modes: &BTreeMap<String, String>) {
        section(ui, "Surround sound");
        ui.checkbox(&mut surround.on, "THX Spatial Audio, for 7.1 and stereo")
            .on_hover_text("Makes it sound as if there were speakers all around you.");
        ui.add_space(6.0);
        grid("surround").show(ui, |ui| {
            ui.label("Mode");
            self.modes(ui, "mode", modes, &mut surround.mode);
            ui.end_row();
        });
        if modes.is_empty() {
            ui.add_space(4.0);
            warning(ui, &format!("{}. It comes with Synapse.", thx::NOT_INSTALLED));
        }

        ui.add_space(8.0);
        ui.label("Other modes for some programs").on_hover_text("They count while the program is in front.");
        ui.add_space(4.0);
        let mut gone = None;
        for (program, mode) in &mut surround.programs {
            ui.horizontal(|ui| {
                let name = egui::Label::new(program.as_str()).truncate();
                ui.add_sized([110.0, 20.0], name).on_hover_text(program.as_str());
                self.modes(ui, program, modes, mode);
                if widgets::remove(ui, program) {
                    gone = Some(program.clone());
                }
            });
        }
        gone.map(|gone| surround.programs.remove(&gone));
        if let Some(program) = self.programs.show(ui, "Add a program") {
            surround.programs.retain(|other, _| !other.eq_ignore_ascii_case(&program));
            surround.programs.insert(program, surround.mode.clone());
        }
    }

    /// A list of all modes. There are hundreds, so it can be searched.
    fn modes(&mut self, ui: &mut Ui, id: &str, modes: &BTreeMap<String, String>, mode: &mut String) {
        let text = modes.get(mode).cloned().unwrap_or_else(|| thx::label(mode));
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        // The space on the right is for the arrow.
        let button = egui::Button::new(text).right_text("     ").min_size(egui::Vec2::new(150.0, 0.0)).truncate();
        ui.push_id(id, |ui| {
            let button = MenuButton::from_button(button).config(config).ui(ui, |ui| {
                ui.set_width(260.0);
                let field = TextEdit::singleline(&mut self.search).desired_width(f32::INFINITY);
                let field = field.hint_text("Search a game").margin(widgets::FIELD);
                ui.add(field).accessible_name("Search a game").request_focus();
                ui.add_space(4.0);
                let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(str::to_owned).collect();
                let is_wanted = |mode: &str, label: &str| {
                    let names = format!("{label} {mode}").to_lowercase();
                    words.iter().all(|word| names.contains(word))
                };
                let usual = Surround::USUAL_MODES.iter().map(|mode| ((*mode).to_owned(), thx::label(mode)));
                let others = modes.iter().filter(|(mode, _)| !Surround::USUAL_MODES.contains(&mode.as_str()));
                let all = usual.chain(others.map(|(mode, label)| (mode.clone(), label.clone())));
                let all: Vec<_> = all.filter(|(mode, label)| is_wanted(mode, label)).collect();
                if all.is_empty() {
                    note(ui, "There is no mode for it.");
                }
                ScrollArea::vertical().max_height(340.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (other, label) in all {
                        if ui.selectable_label(*mode == other, label).clicked() {
                            *mode = other;
                            self.search.clear();
                            ui.close();
                        }
                    }
                });
            });
            widgets::paint_arrow(ui, &button.0);
            button.0.accessible_name("Surround mode");
        });
    }
}

fn effects(ui: &mut Ui, sound: &mut Sound) {
    section(ui, "Effects");
    grid("effects").show(ui, |ui| {
        level(ui, "Bass boost", "Makes low tones louder", &mut sound.bass_boost);
        let hint = "Makes quiet sounds louder and loud ones quieter";
        level(ui, "Normalization", hint, &mut sound.normalization);
        level(ui, "Voice clarity", "Makes voices in games and films easier to understand", &mut sound.voice_clarity);
    });
}

fn volumes(ui: &mut Ui, model: &HeadsetModel, watcher: &Watcher, seen: &Seen) {
    section(ui, "Volume in Windows");
    grid("volumes").show(ui, |ui| {
        let hint = "The output \"Game\", for everything but voice chats. The headset mixes both outputs.";
        volume(ui, "Game", hint, model, Kind::Game, watcher, seen);
        let hint = "The output \"Chat\", which voice chats can use. The wheel at the headset's box mixes both.";
        volume(ui, "Chat", hint, model, Kind::Chat, watcher, seen);
    });
    ui.add_space(4.0);
    note(ui, "These change at once, and are the same in all profiles.");
}

fn volume(ui: &mut Ui, name: &str, hint: &str, model: &HeadsetModel, kind: Kind, watcher: &Watcher, seen: &Seen) {
    let label = ui.label(name).on_hover_text(hint);
    let Some(part) = part_of(seen, model.id, kind) else {
        ui.weak("Not there");
        return ui.end_row();
    };
    ui.horizontal(|ui| {
        let mut percent = (part.level * 100.0).round() as u8;
        ui.spacing_mut().slider_width = 90.0;
        let slider = Slider::new(&mut percent, 0..=100).suffix(" %");
        if ui.add(slider).labelled_by(label.id).on_hover_text(hint).changed() {
            watcher.set_level(part, f32::from(percent) / 100.0);
        }
        let mut is_muted = part.is_muted;
        if ui.checkbox(&mut is_muted, "Mute").changed() {
            watcher.mute(part, is_muted);
        }
    });
    ui.end_row();
}

fn microphone(ui: &mut Ui, model: &HeadsetModel, profile: &mut HeadsetProfile, watcher: &Watcher, seen: &Seen) {
    section(ui, "Your own voice");
    grid("sidetone").show(ui, |ui| {
        let hint = "Plays what the microphone hears in the headset, without any delay. Synapse calls it sidetone.";
        level(ui, "Hear yourself", hint, &mut profile.sidetone);
    });

    let microphone = &mut profile.microphone;
    section(ui, "Effects");
    grid("voice").show(ui, |ui| {
        let hint =
            "The microphone is silent while nothing is louder than this. The closer to 0, the louder it has to be.";
        let gate = ui.checkbox(&mut microphone.gate, "Voice gate").on_hover_text(hint);
        let slider = Slider::new(&mut microphone.gate_below, -80..=0).suffix(" dB");
        ui.add_enabled(microphone.gate, slider).labelled_by(gate.id).on_hover_text(hint);
        ui.end_row();
        level(ui, "Noise reduction", "Takes away fans, keyboards and the like", &mut microphone.noise_reduction);
        level(ui, "Voice clarity", "Makes your voice easier to understand", &mut microphone.clarity);
        level(ui, "Normalization", "Keeps your voice equally loud", &mut microphone.normalization);
    });

    section(ui, "Microphone in Windows");
    grid("volume").show(ui, |ui| {
        volume(ui, "Volume", "How loud others hear you", model, Kind::Microphone, watcher, seen);
    });
    ui.add_space(4.0);
    note(ui, "This changes at once, and is the same in all profiles.");
    ui.add_space(6.0);
    let part = part_of(seen, model.id, Kind::Microphone);
    let mut is_heard = part.is_some_and(|part| seen.heard.as_ref() == Some(&part.endpoint.id));
    let check = ui.add_enabled(part.is_some(), egui::Checkbox::new(&mut is_heard, "Hear it with all effects"));
    if check.on_hover_text("As others hear you, for as long as this window is open").changed() {
        watcher.hear(part.filter(|_| is_heard));
    }
    if !seen.problem.is_empty() {
        warning(ui, &format!("{}.", seen.problem));
    } else if is_heard && part.is_some_and(|part| part.is_muted) {
        note(ui, "The microphone is muted, so there is nothing to hear.");
    }
}

fn sound_equalizer(ui: &mut Ui, sound: &mut Sound) {
    section(ui, "Equalizer");
    presets(ui, SoundEqualizer::ALL, SoundEqualizer::label, &mut sound.equalizer);
    let mut bands = sound.gains().unwrap_or_default();
    if equalizer::show(ui, &mut bands) {
        (sound.equalizer, sound.bands) = (SoundEqualizer::Custom, bands);
    }
    if sound.equalizer == SoundEqualizer::Mode {
        note(ui, "Each surround mode comes with an equalizer of its own. Pull at the line to make another one.");
    } else {
        note(ui, "Pull at the line to change it. A double click puts a point back to 0.");
    }
}

fn voice_equalizer(ui: &mut Ui, microphone: &mut Microphone) {
    section(ui, "Equalizer for your voice");
    presets(ui, VoiceEqualizer::ALL, VoiceEqualizer::label, &mut microphone.equalizer);
    let mut bands = microphone.gains();
    if equalizer::show(ui, &mut bands) {
        (microphone.equalizer, microphone.bands) = (VoiceEqualizer::Custom, bands);
    }
    note(ui, "Pull at the line to change it. A double click puts a point back to 0.");
}

fn presets<T: Copy + PartialEq>(ui: &mut Ui, all: &[T], label: fn(T) -> &'static str, value: &mut T) {
    ui.horizontal_wrapped(|ui| {
        for choice in all {
            ui.selectable_value(value, *choice, label(*choice));
        }
    });
    ui.add_space(8.0);
}

/// How the headset is doing, in a few words.
fn describe(status: Option<&status::Headset>, is_connected: bool, modes: &BTreeMap<String, String>) -> String {
    let Some(status) = status.filter(|_| is_connected) else {
        return if is_connected { String::new() } else { "It is not plugged in.".into() };
    };
    if status.profile.is_empty() {
        return "It is as it was before. What you see here counts once you change something.".into();
    }
    let mode = match status.mode.as_str() {
        "" => "surround off".to_owned(),
        mode => format!("surround \"{}\"", modes.get(mode).cloned().unwrap_or_else(|| thx::label(mode))),
    };
    format!("Profile \"{}\"  ·  {mode}", status.profile)
}
