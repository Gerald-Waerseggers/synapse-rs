//! Finds out what `src/devices.rs` has to know about another device. It only asks, and changes nothing.
//!
//! * `cargo run --example describe` lists the parts of all of Razer's devices that are plugged in.
//! * `cargo run --example describe 0083` asks the mouse with that number what it has.

use std::collections::BTreeSet;

use synapse_rs::action::Action;
use synapse_rs::audio;
use synapse_rs::devices::{MICE, RAZER};
use synapse_rs::hid::{self, Access, Layout};
use synapse_rs::mouse::{Ask, Link, Trouble};
use synapse_rs::razer::{self, Command, Function, Stages};

fn main() {
    match std::env::args().nth(1).map(|number| u16::from_str_radix(&number, 16)) {
        None => list(),
        Some(Ok(product)) => ask(product),
        Some(Err(_)) => eprintln!("The number has four digits, such as 0083."),
    }
}

/// The number of a product, and which of its parts this is.
fn parts_of(path: &str) -> Option<(u16, String)> {
    let path = path.to_lowercase();
    let (_, rest) = path.split_once(&format!("vid_{RAZER:04x}&pid_"))?;
    let part = rest.get(5..)?.split('#').next()?;
    Some((u16::from_str_radix(rest.get(..4)?, 16).ok()?, part.to_owned()))
}

fn list() {
    let paths = hid::all();
    let products: BTreeSet<u16> = paths.iter().filter_map(|path| parts_of(path)).map(|(product, _)| product).collect();
    for product in products {
        println!("product: {product:#06x}, synapse: {product}");
        let mut lines: Vec<String> = paths
            .iter()
            .filter_map(|path| Some((parts_of(path).filter(|(other, _)| *other == product)?.1, path)))
            .map(|(part, path)| format!("  {part:<12} {}", describe(path)))
            .collect();
        lines.sort();
        lines.iter().for_each(|line| println!("{line}"));
        for (name, place, settings) in audio::describe(product) {
            let place = place.to_uppercase();
            let part = place.split_once("&MI_").and_then(|(_, rest)| rest.get(..2)).unwrap_or("??");
            let thx = if settings.is_empty() { "" } else { ", with THX Spatial Audio" };
            println!("  MI_{part}        \"{name}\"{thx}");
        }
        println!();
    }
    println!("To ask a mouse what it has: cargo run --example describe 0083");
}

/// What a part is for, as far as its layout tells.
fn describe(path: &str) -> String {
    let Some(layout) = hid::open(path, Access::Features).ok().and_then(|device| Layout::of(&device)) else {
        return "cannot be opened".into();
    };
    let kind = match (layout.page, layout.usage) {
        (1, 2) => "mouse",
        (1, 6) => "keyboard",
        (12, 1) => "media keys",
        (1, 0x80) => "power keys",
        _ => "",
    };
    let messages = if layout.feature_size == razer::SIZE + 1 { ", takes messages as Razer's mice do" } else { "" };
    let sizes = format!("in {}, out {}", layout.input_size, layout.output_size);
    format!("page {:x}, usage {:x}, {sizes} {kind}{messages}", layout.page, layout.usage)
}

fn ask(product: u16) {
    let takes_messages = |path: &&String| {
        let device = hid::open(path, Access::Features).ok();
        parts_of(path).is_some_and(|(other, _)| other == product)
            && device
                .and_then(|device| Layout::of(&device))
                .is_some_and(|layout| layout.feature_size == razer::SIZE + 1)
    };
    let paths = hid::all();
    let Some(path) = paths.iter().find(takes_messages) else {
        return eprintln!("There is no device with this number that takes such messages.");
    };
    println!("messages: {}", parts_of(path).map(|(_, part)| part).unwrap_or_default());
    for transaction in [0x1f, 0x3f, 0xff] {
        // Without a cable it takes longer, and that does no harm to the others.
        let Some(mouse) = Link::to(path, transaction, true) else { break };
        match mouse.ask(razer::GET_FIRMWARE, &[]) {
            // It wants another number.
            Err(Trouble::NoAnswer | Trouble::Refused(_)) => {}
            Err(Trouble::Asleep) => return eprintln!("It is asleep. Move it, and try again."),
            Err(Trouble::Gone) => break,
            Ok(firmware) => {
                println!("transaction: {transaction:#04x}");
                println!("firmware {}.{}", firmware[0], firmware[1]);
                if tell(&mouse).is_err() {
                    eprintln!("It stopped answering.");
                }
                return;
            }
        }
    }
    eprintln!("It does not answer.");
}

fn tell(mouse: &Link) -> Result<(), Trouble> {
    // It may not know some of these.
    let try_it = |command: Command, content: &[u8]| match mouse.ask(command, content) {
        Err(Trouble::Refused(_)) => Ok(None),
        answer => answer.map(Some),
    };
    if let Some(stages) = try_it(razer::GET_STAGES, &[0])?.and_then(|answer| Stages::read(&answer)) {
        println!("steps of the sensitivity: {:?}, now at number {}", stages.dpi, stages.active);
    }
    if let Some(polling) = try_it(razer::GET_POLLING, &[])? {
        println!("reports per second: {}", 1000 / u16::from(polling[0].max(1)));
    }
    let battery = try_it(razer::GET_BATTERY, &[])?;
    println!("wireless: {}", battery.is_some_and(|answer| answer[1] > 0));
    let mut sensor = None;
    for number in 0..16 {
        if sensor.is_none() && try_it(razer::GET_SURFACE, &[0, number])?.is_some() {
            sensor = Some(number);
        }
    }
    println!("sensor: {sensor:?}");

    let Some(buttons) = try_it(razer::GET_BUTTONS, &[])? else { return Ok(()) };
    println!("buttons, with what they do now:");
    for code in &buttons[1..=usize::from(buttons[0])] {
        let known = MICE.iter().flat_map(|model| model.buttons).find(|button| button.code == *code);
        let function = try_it(razer::GET_BUTTON, &[0, *code, 0])?.and_then(|answer| Function::read(&answer));
        let action = function.map(|function| match Action::of(function) {
            Some(action) => action.label(),
            None => format!("function {} with {:?}", function.kind, function.data),
        });
        let name = known.map_or("not known, so this one is new", |button| button.name);
        println!("  code: {code:#04x}  {name}: {}", action.unwrap_or_else(|| "cannot be changed".into()));
    }
    Ok(())
}
