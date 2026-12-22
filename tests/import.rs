//! Takes over settings from a database like that of Synapse. All of it is made up.

use std::fs;
use std::path::PathBuf;

use synapse_rs::action::{Action, Click, Dpi, Media, Play, Shortcut, Switch};
use synapse_rs::devices::{HEADSETS, MICE};
use synapse_rs::json::Json;
use synapse_rs::leveldb;
use synapse_rs::settings::{Level, SoundEqualizer, VoiceEqualizer};
use synapse_rs::synapse;

const MOUSE: &str = r#"{"activeProfile":"g2","profiles":[
    {"guid":"g1","name":"Default","pollingRate":1000,
     "dpiStages":{"active":2,"count":3,"stages":[{"x":400,"y":400,"visible":true,"index":1},
        {"x":800,"y":800,"visible":true,"index":2},{"x":1600,"y":1600,"visible":false,"index":3}]},
     "mappings":[]},
    {"guid":"g3","name":"Keys","pollingRate":125,"pollingRateWireless":1000,"mappings":[
     {"inputID":"Button4","isHyperShift":false,"outputType":"keyboardGroup",
      "keyboardGroup":{"key":"KEY_A","keyGroup":0,"modifiers":["KEY_LEFT_CTRL","KEY_RIGHT_ALT"]}},
     {"inputID":"Button5","isHyperShift":false,"outputType":"keyboardGroup",
      "keyboardGroup":{"key":"KEY_NUMPAD_PLUS","modifiers":[],"turboMode":{"isTurbo":true,"keysPerSecond":7}}},
     {"inputID":"ScrollButton","isHyperShift":false,"outputType":"keyboardGroup",
      "keyboardGroup":{"key":"KEY_LEFT_SHIFT","modifiers":[]}},
     {"inputID":"DKM_SB_03","isHyperShift":false,"outputType":"sensitivityGroup",
      "sensitivityGroup":{"sensitivityAssignment":"DPI_Clutch","x":400,"y":400}},
     {"inputID":"RightClick","isHyperShift":true,"outputType":"sensitivityGroup",
      "sensitivityGroup":{"sensitivityAssignment":"DPI_OnTheFly"}},
     {"inputID":"LeftClick","isHyperShift":true,"outputType":"launchGroup","launchGroup":{"path":"C:\\a b.exe"}},
     {"inputID":"ScrollUp","isHyperShift":true,"outputType":"launchGroup","launchGroup":{"url":"https://example.com"}},
     {"inputID":"ScrollDown","isHyperShift":true,"outputType":"profileNavigationGroup",
      "profileNavigationGroup":{"profileNavigationAssignment":"PreviousProfile"}},
     {"inputID":"DKM_SB_03","isHyperShift":true,"outputType":"textBlockGroup","textBlockGroup":{"text":"Hi"}},
     {"inputID":"Button4","isHyperShift":true,"outputType":"win8ShortcutsGroup",
      "win8ShortcutsGroup":{"windowsShortcutAssignment":"OfficeZoomIn"}}]},
    {"guid":"g2","name":"Default","pollingRate":500,"mappings":[
     {"inputID":"Button4","isHyperShift":false,"outputType":"win8ShortcutsGroup",
      "win8ShortcutsGroup":{"windowsShortcutAssignment":"SwitchApps"}},
     {"inputID":"Button5","isHyperShift":false,"outputType":"hyperShiftGroup","hyperShiftGroup":{}},
     {"inputID":"LeftClick","isHyperShift":true,"outputType":"mouseGroup",
      "mouseGroup":{"mouseAssignment":"Click","turboMode":{"isTurbo":true,"keysPerSecond":20}}},
     {"inputID":"ScrollUp","isHyperShift":true,"outputType":"mouseGroup","mouseGroup":{"mouseAssignment":"ScrollLeft"}},
     {"inputID":"DKM_SB_03","isHyperShift":true,"outputType":"macroGroup",
      "macroGroup":{"guid":"m1","name":"Jump","macroPlaybackOption":"NTimes","repeatCount":4}},
     {"inputID":"ScrollButton","isHyperShift":false,"outputType":"profileNavigationGroup",
      "profileNavigationGroup":{"profileNavigationAssignment":"Specific","guid":"g1"}},
     {"inputID":"RightClick","isHyperShift":true,"outputType":"sensitivityGroup",
      "sensitivityGroup":{"sensitivityAssignment":"DPI_Up"}},
     {"inputID":"ScrollDown","isHyperShift":true,"outputType":"multimediaGroup",
      "multimediaGroup":{"multimediaAssignment":"VolumeDown"}},
     {"inputID":"Button4","isHyperShift":true,"outputType":"somethingNew","somethingNew":{}},
     {"inputID":"NoSuchButton","isHyperShift":false,"outputType":"disableGroup"}]}]}"#;

const HEADSET: &str = r#"{"activeProfile":"h1","profiles":[
    {"guid":"h1","name":"Zu Hause \u2013 \"laut\"","thxSpatialAudio":{"isEnabled":false},
     "micSideTone":{"isEnabled":true,"value":63},"bassBoost":{"isEnabled":true,"value":70},
     "micAmbientNoiseReduction":{"isEnabled":true,"value":100},
     "equalizer":{"mode":"custom","customBands":[{"frequency":31,"decibel":5},{"frequency":63,"decibel":2},
        {"frequency":125,"decibel":-2},{"frequency":250,"decibel":0},{"frequency":500,"decibel":0},
        {"frequency":1000,"decibel":0},{"frequency":2000,"decibel":0},{"frequency":4000,"decibel":0},
        {"frequency":8000,"decibel":0},{"frequency":16000,"decibel":-12}]},
     "audioEqualizer":{"selectedMode":"standard","presets":{"selectedPreset":{"standard":"movie","esports":"csgo"},
        "standard":[{"name":"game","current":[-3,-3,-4,0,5,5,4,1,0,-1]},
        {"name":"movie","current":[1,1,1,1,1,1,1,1,1,2]},{"name":"custom","current":[0,0,0,0,0,0,0,0,0,0]}],
        "esports":[{"name":"csgo","current":[-5,-4,3,5,3,-2,1,5,4,-4]}]}}},
    {"guid":"h2","name":"Game","audioEqualizer":{"selectedMode":"esports","presets":{
        "selectedPreset":{"standard":"game","esports":"csgo"},"standard":[],
        "esports":[{"name":"csgo","current":[-5,-4,3,5,3,-2,1,5,4,-4]}]}}}]}"#;

/// Writes a number with seven bits in each byte.
fn number(mut number: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    while number >= 0x80 {
        bytes.push(number as u8 | 0x80);
        number >>= 7;
    }
    bytes.push(number as u8);
    bytes
}

/// Compresses in the simplest way: some of it as it is, and a repeated text at the end as a copy.
fn pack(block: &[u8]) -> Vec<u8> {
    let mut packed = number(block.len());
    let copy = 8;
    let (start, end) = block.split_at(block.len() - copy);
    let at = start.windows(copy).rposition(|piece| piece == end).filter(|at| start.len() - at < 0x10000);
    let literal = if at.is_some() { start } else { block };
    for piece in literal.chunks(0x1_0000) {
        packed.push(61 << 2);
        packed.extend(((piece.len() - 1) as u16).to_le_bytes());
        packed.extend(piece);
    }
    if let Some(at) = at {
        packed.push(((copy - 1) << 2) as u8 | 2);
        packed.extend(((start.len() - at) as u16).to_le_bytes());
    }
    packed
}

/// A block with entries, whose names only have what differs from the one before.
fn block(entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let (mut block, mut before) = (Vec::new(), Vec::<u8>::new());
    for (name, content) in entries {
        let same = before.iter().zip(name).take_while(|(one, other)| one == other).count();
        block.extend([number(same), number(name.len() - same), number(content.len())].concat());
        block.extend(&name[same..]);
        block.extend(content);
        before.clone_from(name);
    }
    // One place where to start, and how many there are.
    block.extend([0, 0, 0, 0, 1, 0, 0, 0]);
    block
}

/// A name, the number of the change, and the content unless it was deleted.
type Entry<'a> = (&'a [u8], u64, Option<Vec<u8>>);

/// A file with a block of entries. The name of each has the number of the change.
fn table(entries: &[Entry], packed: bool) -> Vec<u8> {
    let named = entries.iter().map(|(name, change, content)| {
        let tail = change << 8 | u64::from(content.is_some());
        ([*name, &tail.to_le_bytes()].concat(), content.clone().unwrap_or_default())
    });
    let mut file = Vec::new();
    let mut add = |content: Vec<u8>, packed: bool| {
        let start = file.len();
        let content = if packed { pack(&content) } else { content };
        file.extend(&content);
        file.extend([u8::from(packed), 0, 0, 0, 0]);
        [number(start), number(content.len())].concat()
    };
    let place = add(block(&named.collect::<Vec<_>>()), packed);
    let index = add(block(&[(b"zzz".to_vec(), place)]), false);
    let mut end = [vec![0, 0], index].concat();
    end.resize(48, 0);
    file.extend(end);
    file
}

/// A file with the newest changes. Records are cut at the end of each 32 KB.
fn log(changes: &[(&[u8], Option<Vec<u8>>)], first: u64) -> Vec<u8> {
    let mut record = [first.to_le_bytes().as_slice(), &(changes.len() as u32).to_le_bytes()].concat();
    for (name, content) in changes {
        record.push(content.is_some().into());
        record.extend([number(name.len()), name.to_vec()].concat());
        if let Some(content) = content {
            record.extend([number(content.len()), content.clone()].concat());
        }
    }
    let mut file = Vec::new();
    let mut rest = record.as_slice();
    let mut is_first = true;
    while !rest.is_empty() {
        let (part, next) = rest.split_at(rest.len().min(0x8000 - 7));
        let kind = [[3, 4], [2, 1]][usize::from(is_first)][usize::from(next.is_empty())];
        file.extend([0, 0, 0, 0]);
        file.extend((part.len() as u16).to_le_bytes());
        file.push(kind);
        file.extend(part);
        (rest, is_first) = (next, false);
    }
    file
}

fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// Text as browsers keep it: with one byte for each letter if that is possible.
fn text(text: &str) -> Vec<u8> {
    if text.chars().all(|letter| u32::from(letter) < 0x100) {
        std::iter::once(1).chain(text.chars().map(|letter| letter as u8)).collect()
    } else {
        std::iter::once(0).chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()
    }
}

const MOUSE_NAME: &[u8] = b"_https://example.com\0\x01synapse_131";
const HEADSET_NAME: &[u8] = b"_https://example.com\0\x01synapse_1312";

#[test]
fn the_newest_version_of_each_entry_counts() {
    let folder = folder("newest");
    let some = |text: &str| Some(text.as_bytes().to_vec());
    let old = table(&[(b"a", 3, some("old")), (b"ab", 4, some("kept kept kept kept")), (b"c", 5, some("gone"))], true);
    fs::write(folder.join("000001.ldb"), old).unwrap();
    fs::write(folder.join("000002.ldb"), table(&[(b"a", 9, some("newer")), (b"c", 10, None)], false)).unwrap();
    fs::write(folder.join("000003.log"), log(&[(b"a", some("newest")), (b"d", some(&"long ".repeat(20_000)))], 11))
        .unwrap();
    fs::write(folder.join("000004.ldb"), b"this is no table").unwrap();
    fs::write(folder.join("LOCK"), b"").unwrap();
    let entries = leveldb::read(&folder).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[b"a".as_slice()], b"newest");
    assert_eq!(entries[b"ab".as_slice()], b"kept kept kept kept");
    assert_eq!(entries[b"d".as_slice()].len(), 100_000);
}

#[test]
fn a_mouse_is_taken_over() {
    let folder = folder("mouse");
    let entries = [(MOUSE_NAME, 7, Some(text(MOUSE)))];
    fs::write(folder.join("000001.ldb"), table(&entries, true)).unwrap();
    let settings = synapse::read(&leveldb::read(&folder).unwrap()).unwrap();
    let mouse = settings.mouse(&MICE[0]);
    // Buttons go by the names, so two cannot be the same.
    let names: Vec<&str> = mouse.profiles.iter().map(|profile| profile.name.as_str()).collect();
    assert_eq!((names.as_slice(), mouse.profile.as_str()), (["Default", "Keys", "Default 2"].as_slice(), "Default 2"));
    let [first, keys, second] = &mouse.profiles[..] else { panic!() };
    assert_eq!((first.dpi.as_slice(), first.stage), ([400, 800].as_slice(), 2));
    assert_eq!((keys.polling, second.polling), (1000, 500));

    let macro_ = Action::Macro { name: "Jump".into(), play: Play::Times(4) };
    assert_eq!(second.buttons["back"], Action::Windows(Shortcut::SwitchApps));
    assert_eq!(second.buttons["forward"], Action::Hypershift);
    assert_eq!(second.buttons["wheel"], Action::Profile(Switch::To("Default".into())));
    assert_eq!(second.buttons.len(), 3);
    assert_eq!(second.hypershift["left"], Action::TurboClick { button: Click::Left, per_second: 20 });
    assert_eq!(second.hypershift["wheel-up"], Action::Click(Click::ScrollLeft));
    assert_eq!(second.hypershift["dpi"], macro_);
    assert_eq!(second.hypershift["right"], Action::Dpi(Dpi::Up));
    assert_eq!(second.hypershift["wheel-down"], Action::Media(Media::VolumeDown));
    assert_eq!(second.hypershift.len(), 5);

    assert_eq!(keys.buttons["back"], Action::Key("Ctrl+AltGr+A".parse().unwrap()));
    assert_eq!(keys.buttons["forward"], Action::TurboKey { keys: "NumPlus".parse().unwrap(), per_second: 7 });
    assert_eq!(keys.buttons["wheel"], Action::Key("Shift".parse().unwrap()));
    assert_eq!(keys.buttons["dpi"], Action::Dpi(Dpi::Clutch(400)));
    let open = |file: &str| Action::Open { file: file.into(), arguments: String::new() };
    assert_eq!(keys.hypershift["left"], open(r"C:\a b.exe"));
    assert_eq!(keys.hypershift["wheel-up"], open("https://example.com"));
    assert_eq!(keys.hypershift["right"], Action::Dpi(Dpi::Wheel));
    assert_eq!(keys.hypershift["wheel-down"], Action::Profile(Switch::Previous));
    assert_eq!(keys.hypershift["dpi"], Action::Text("Hi".into()));
    assert_eq!(keys.hypershift["back"], Action::Windows(Shortcut::LargerPage));

    assert_eq!(settings.macros.len(), 1);
    assert_eq!((settings.macros[0].name.as_str(), settings.macros[0].steps.len()), ("Jump", 0));
}

#[test]
fn a_headset_is_taken_over() {
    let folder = folder("headset");
    fs::write(folder.join("000003.log"), log(&[(HEADSET_NAME, Some(text(&HEADSET.replace("Zu", "Ż"))))], 1)).unwrap();
    let settings = synapse::read(&leveldb::read(&folder).unwrap()).unwrap();
    assert!(settings.mice.is_empty());
    let headset = settings.headset(&HEADSETS[0]);
    let [home, game] = &headset.profiles[..] else { panic!() };
    assert_eq!((home.name.as_str(), headset.profile.as_str()), ("Ż Hause – \"laut\"", "Ż Hause – \"laut\""));
    assert!(!home.surround.on && game.surround.on);
    assert_eq!(home.sidetone, Level { on: true, level: 63 });
    assert_eq!(home.sound.bass_boost, Level { on: true, level: 70 });
    assert_eq!(home.microphone.noise_reduction, Level { on: true, level: 100 });
    assert_eq!(home.microphone.equalizer, VoiceEqualizer::Custom);
    assert_eq!(home.microphone.bands, [5, 2, -2, 0, 0, 0, 0, 0, 0, -12]);
    // Somebody changed Synapse's own preset.
    assert_eq!(home.sound.equalizer, SoundEqualizer::Custom);
    assert_eq!(home.sound.bands, [1, 1, 1, 1, 1, 1, 1, 1, 1, 2]);
    assert_eq!(game.sound.equalizer, SoundEqualizer::CounterStrike);
}

#[test]
fn json_is_read() {
    let json = Json::read(r#" {"a": [1, -2.5e2, true, null, "x\n\u00e9\ud83d\ude00\/"], "b": {}} "#).unwrap();
    let list = json.get("a").list();
    assert_eq!((list[0].number(), list[1].number()), (Some(1.0), Some(-250.0)));
    assert!(list[2].is_true() && list[3] == Json::Null);
    assert_eq!(list[4].text(), Some("x\né😀/"));
    assert_eq!((json.get("b").get("c"), json.get("d")), (&Json::Null, &Json::Null));
    for text in ["", "{", "[1,]", "{\"a\" 1}", "\"open", "[1] 2", "nul", "\"\\u12\"", "--"] {
        assert_eq!(Json::read(text), None, "{text}");
    }
    assert_eq!(Json::read(&"[".repeat(100_000)), None);
}
