use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use synapse_rs::action::{Action, Click, Dpi, Media, Play, Shortcut, Sound as SoundAction, Switch};
use synapse_rs::devices::MICE;
use synapse_rs::keys::{Key, Keys};
use synapse_rs::macros::Macro;
use synapse_rs::settings::{
    Headset, HeadsetProfile, Level, Lift, Mouse, MouseProfile, Part, Parts, Settings, SoundEqualizer, Source, Trial,
    VoiceEqualizer, current, neighbour,
};

/// A new, empty folder.
fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn with_mouse(mouse: Mouse) -> Settings {
    Settings { mice: BTreeMap::from([("basilisk-x-hyperspeed".into(), mouse)]), ..Default::default() }
}

/// Settings with something of everything.
fn full() -> Settings {
    let keys = |text: &str| text.parse::<Keys>().unwrap();
    let mut profile =
        MouseProfile { name: "Game \"1\"".into(), programs: vec!["game.exe".into()], ..Default::default() };
    (profile.polling, profile.dpi, profile.stage) = (500, vec![400, 800], 1);
    let actions = [
        ("right", Action::Off),
        ("wheel", Action::Click(Click::Double)),
        ("wheel-up", Action::TurboClick { button: Click::Left, per_second: 12 }),
        ("wheel-down", Action::TurboKey { keys: keys("Shift+\\"), per_second: 3 }),
        ("back", Action::Macro { name: "Combo".into(), play: Play::Times(3) }),
        ("forward", Action::Hypershift),
        ("dpi", Action::Dpi(Dpi::Clutch(400))),
    ];
    profile.buttons = actions.into_iter().map(|(button, action)| (button.into(), action)).collect();
    let actions = [
        ("left", Action::Key(keys("Ctrl+NumPlus"))),
        ("right", Action::Media(Media::ThisPc)),
        ("wheel", Action::Windows(Shortcut::ShowDesktop)),
        ("wheel-up", Action::Profile(Switch::Next)),
        ("wheel-down", Action::Profile(Switch::To("Default".into()))),
        ("back", Action::Open { file: r"C:\Program Files\a.exe".into(), arguments: "--b".into() }),
        ("dpi", Action::Text("Hello\nWorld".into())),
        ("forward", Action::Sound(SoundAction::MuteMicrophone)),
    ];
    profile.hypershift = actions.into_iter().map(|(button, action)| (button.into(), action)).collect();
    let mouse = Mouse {
        profile: "Game \"1\"".into(),
        sleep_after: 9,
        low_battery: 20,
        lift: Lift::HighLow,
        profiles: vec![MouseProfile::default(), profile],
    };
    let mut settings = with_mouse(mouse);

    let mut profile = HeadsetProfile { sidetone: Level { on: true, level: 63 }, ..Default::default() };
    (profile.surround.on, profile.surround.mode) = (false, "ApexLegends_imm".into());
    profile.surround.programs.insert("vlc.exe".into(), "Cinema Mode".into());
    (profile.sound.equalizer, profile.sound.bands) = (SoundEqualizer::Custom, [1, 2, 3, 4, 5, 6, -7, -8, -9, 12]);
    (profile.microphone.equalizer, profile.microphone.gate) = (VoiceEqualizer::Broadcast, true);
    settings.headsets.insert(
        "kraken-tournament-edition".into(),
        Headset { profile: "Default".into(), parts: None, profiles: vec![profile] },
    );
    let steps = ["press Ctrl", "wait 20", "release Ctrl", "type a = \"b\""].map(|step| step.parse().unwrap());
    settings.macros.push(Macro { name: "Combo".into(), steps: steps.into() });
    settings
}

#[test]
fn a_file_keeps_everything() {
    let settings = full();
    let text = settings.to_toml();
    assert_eq!(Settings::from_toml(&text).unwrap(), settings, "{text}");

    let path = folder("keeps").join("new").join("settings.toml");
    assert_eq!(Settings::load(&path), Ok(None));
    settings.save(&path).unwrap();
    assert_eq!(Settings::load(&path), Ok(Some(settings)));
}

#[test]
fn a_file_is_easy_to_write_by_hand() {
    let text = "\u{feff}
        [mice.basilisk-x-hyperspeed]\r
        profile = \"Work\"
        [[mice.basilisk-x-hyperspeed.profiles]]
        name = \"Work\"
        dpi = [810, 90]
        [mice.basilisk-x-hyperspeed.profiles.buttons]
        back = { key = \"Ctrl+Shift+A\" }
        forward = \"off\"
        dpi = { macro = { name = \"Hi\", play = \"while-held\" } }
        [[macros]]
        name = \"Hi\"
        steps = [\"press H\", \"release H\"]
    ";
    let settings = Settings::from_toml(text).unwrap();
    let mouse = settings.mouse(&MICE[0]);
    let profile = &mouse.profiles[0];
    // They are brought to what the mouse can do.
    assert_eq!(profile.dpi, [800, 100]);
    assert_eq!((mouse.sleep_after, profile.polling), (5, 1000));
    assert_eq!(profile.buttons["back"], Action::Key("Ctrl+Shift+A".parse().unwrap()));
    assert_eq!(profile.buttons["forward"], Action::Off);
    assert_eq!(profile.buttons["dpi"], Action::Macro { name: "Hi".into(), play: Play::WhileHeld });
    assert_eq!(settings.macros[0].steps.len(), 2);
}

#[test]
fn numbers_are_brought_into_range() {
    let mut mouse = Mouse { sleep_after: 0, low_battery: 90, profiles: Vec::new(), ..Default::default() };
    let mut fitted = Settings::from_toml(&with_mouse(mouse.clone()).to_toml()).unwrap().mouse(&MICE[0]);
    assert_eq!((fitted.sleep_after, fitted.low_battery, fitted.profiles.len()), (1, 50, 1));

    let dpi = vec![0, 25_000, 1234, 800, 900, 1000, 1100];
    mouse.profiles = vec![MouseProfile { dpi, stage: 9, polling: 600, ..Default::default() }];
    fitted = Settings::from_toml(&with_mouse(mouse).to_toml()).unwrap().mouse(&MICE[0]);
    let profile = &fitted.profiles[0];
    assert_eq!(
        (profile.dpi.as_slice(), profile.stage, profile.polling),
        ([100, 16000, 1250, 800, 900].as_slice(), 5, 500)
    );

    let mut settings = full();
    let profile = &mut settings.headsets.get_mut("kraken-tournament-edition").unwrap().profiles[0];
    (profile.sidetone.level, profile.sound.bands[0], profile.microphone.gate_below) = (200, 99, 20);
    let settings = Settings::from_toml(&settings.to_toml()).unwrap();
    let profile = &settings.headsets["kraken-tournament-edition"].profiles[0];
    assert_eq!((profile.sidetone.level, profile.sound.bands[0], profile.microphone.gate_below), (100, 12, 0));
}

#[test]
fn a_problem_says_where_it_is() {
    let problem = Settings::from_toml("\n\n[mice.basilisk-x-hyperspeed]\nsleep-after = \"long\"").unwrap_err();
    assert!(problem.starts_with("line 4: "), "{problem}");
    let text = "[[mice.basilisk-x-hyperspeed.profiles]]\nname = \"A\"\nbuttons = { side = \"off\" }";
    let problem = Settings::from_toml(text).unwrap_err();
    assert_eq!(problem, "the Basilisk X HyperSpeed has no button \"side\"");
    let text = "[[macros]]\nname = \"A\"\nsteps = [\"press Banana\"]";
    let problem = Settings::from_toml(text).unwrap_err();
    assert!(problem.starts_with("line 3: ") && problem.contains("Banana"), "{problem}");
}

#[test]
fn keys_have_names() {
    for key in Key::all() {
        let name = key.name();
        assert_eq!(name.parse(), Ok(key), "{name}");
        assert_eq!(Key::from_scan_code(key.scan_code()), Some(key), "{name}");
        assert!(!key.label().trim().is_empty(), "{name}");
    }
    let keys: Keys = " shift+ctrl + a".parse().unwrap();
    assert_eq!((keys.modifiers, keys.key, keys.to_string()), (3, Some(Key(4)), "Ctrl+Shift+A".into()));
    assert_eq!("AltGr".parse::<Keys>().unwrap(), Keys { modifiers: 64, key: None });
    for text in ["", "A+B", "Ctrl+", "Hyper+A"] {
        assert!(text.parse::<Keys>().is_err(), "{text}");
    }
}

#[test]
fn a_program_can_have_its_own_profile() {
    let profile = |name: &str, programs: &[&str]| MouseProfile {
        name: name.into(),
        programs: programs.iter().map(|program| (*program).into()).collect(),
        ..Default::default()
    };
    let mut profiles = vec![profile("A", &[]), profile("B", &["game.exe", "Other.exe"]), profile("C", &["game.exe"])];
    assert_eq!(current(&profiles, "C", "notepad.exe"), 2);
    assert_eq!(current(&profiles, "C", "GAME.exe"), 1);
    assert_eq!(current(&profiles, "A", "other.exe"), 1);
    // One that was deleted.
    assert_eq!(current(&profiles, "D", ""), 0);

    let mut go = |chosen: &str, to: Switch| neighbour(&mut profiles, chosen, &to);
    assert_eq!(go("A", Switch::Next).as_deref(), Some("B"));
    assert_eq!(go("C", Switch::Next).as_deref(), Some("A"));
    assert_eq!(go("A", Switch::Previous).as_deref(), Some("C"));
    assert_eq!(go("A", Switch::To("B".into())).as_deref(), Some("B"));
    assert_eq!(go("A", Switch::To("D".into())), None);
}

#[test]
fn the_program_follows_the_files() {
    let path = folder("follows").join("settings.toml");
    let first = full();
    first.save(&path).unwrap();
    let mut source = Source::new(path.clone());
    assert_eq!(source.changed(), Some(Ok(first)));
    assert_eq!(source.changed(), None);
    assert!(!source.is_trying());

    let mut second = full();
    second.macros.clear();
    second.save(&path).unwrap();
    assert_eq!(source.changed(), Some(Ok(second.clone())));

    // Something that is only tried counts for as long as the window is there.
    let mut third = full();
    third.macros[0].name = "Other".into();
    let trial = Trial::start(&third, &path).unwrap();
    assert_eq!(source.changed(), Some(Ok(third.clone())));
    assert!(source.is_trying());
    third.macros[0].steps.clear();
    trial.change(&third).unwrap();
    assert_eq!(source.changed(), Some(Ok(third)));
    drop(trial);
    assert_eq!(source.changed(), Some(Ok(second)));
    assert!(!source.is_trying());
}

#[test]
fn an_output_and_a_microphone_can_be_a_headset() {
    let part = |id: &str| Part { name: "Headset (X)".into(), id: id.into(), device: r"USB\VID_1&PID_2&MI_00".into() };
    let parts = Parts { name: "My \"X\"".into(), output: Some(part("a")), microphone: None };
    let headset = Headset::of(parts);
    // It sounds as before until somebody changes something, also in a new profile.
    for profile in [&headset.profiles[0], &headset.usual_profile()] {
        assert!(!profile.surround.on && !profile.sidetone.on);
        assert!(profile.sound.is_plain() && profile.microphone.is_plain());
    }
    assert!(!HeadsetProfile::default().sound.is_plain());

    let settings = Settings { headsets: BTreeMap::from([("x".into(), headset)]), ..Default::default() };
    assert_eq!(Settings::from_toml(&settings.to_toml()).unwrap(), settings);
    // Without a profile it gets one that changes nothing.
    let short = "[headsets.x]\nprofiles = []\n[headsets.x.parts]\nname = \"X\"\n";
    let settings = Settings::from_toml(short).unwrap();
    assert!(settings.headsets["x"].profiles[0].sound.is_plain());
    // The models that the program knows find their parts by themselves.
    let wrong = short.replace("headsets.x", "headsets.kraken-tournament-edition");
    assert!(Settings::from_toml(&wrong).unwrap_err().contains("kraken-tournament-edition"));
}
