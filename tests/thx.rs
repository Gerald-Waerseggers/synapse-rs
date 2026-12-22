//! Talks to a stand-in for the THX service, which has the same rules as the real one.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use synapse_rs::settings::{HeadsetProfile, Level, SoundEqualizer};
use synapse_rs::thx::message::{Message, Value};
use synapse_rs::thx::{Client, Sound};

const TYPE: &str = "type.googleapis.com/thx.sa.";

/// What the service has, and what happened to it.
#[derive(Default)]
struct Service {
    /// Nothing until somebody told it which device to look after.
    state: Option<Message>,
    /// The names of the messages that it got.
    asked: Vec<String>,
    /// How many times somebody else changes something right before a change arrives.
    disturbed: usize,
}

/// The state as Synapse leaves it, with something that this program knows nothing of.
fn state() -> Message {
    let room = Message::default().with(1, "Mixing Room").with(2, [1.0, 2.0, 3.0].as_slice());
    Message::default()
        .with(1, 19)
        .with(2, true)
        .with(3, r"usb\1532\0520")
        .with(4, "Headphones")
        .with(5, "Game Mode")
        .with(6, [1.5; 31].as_slice())
        .with(8, "Headphones5")
        .with(10, 40.0)
        .with(12, &room)
        .with(99, "something new")
}

impl Service {
    fn answer(&mut self, parts: &[Vec<u8>]) -> Vec<u8> {
        // The real one says nothing at all to others.
        let [address, name, content] = parts else { panic!("{parts:?}") };
        assert!(address.starts_with(b"x-address:") && name.starts_with(b"x-originator:"));
        let whole = Message::read(content.strip_prefix(b"x-payload:").unwrap()).unwrap();
        assert_eq!(whole.text(2).as_bytes(), name.strip_prefix(b"x-originator:").unwrap());
        let envelope = whole.message(1).unwrap();
        let kind = envelope.text(1).strip_prefix(TYPE).unwrap().to_owned();
        let message = envelope.message(2).unwrap();
        self.asked.push(kind.clone());

        if self.disturbed > 0 && kind != "Register" {
            self.disturbed -= 1;
            let state = self.state.as_mut().unwrap();
            state.set(1, state.number(1) as u32 + 1);
        }
        let Some(state) = &mut self.state else {
            return b"x-Exception:Cannot get state for current device. Current Output Device Id = ".to_vec();
        };
        let mut result = Message::default();
        if kind == "Register" {
            assert_eq!(message.number(1), u64::from(std::process::id()));
        } else if message.number(1) != state.number(1) + 1 {
            result = result.with(1, 0x8000_000c_u32).with(2, "Unable to apply state. Requested state is out of date");
        } else if kind == "SetPreset" {
            let key = message.message(3).unwrap();
            assert_eq!((key.text(4), key.text(5)), ("Headphones".into(), r"usb\1532\0520".into()));
            if key.text(1) == "No Such Mode" {
                result = result.with(1, 0x8007_139f_u32).with(2, "Failed to retrieve preset");
            } else {
                *state = state.clone().with(1, message.number(1) as u32).with(5, key.text(1).as_str());
                *state = state.clone().with(2, key.is_on(3)).with(6, [2.5; 31].as_slice());
            }
        } else {
            assert_eq!(kind, "State");
            *state = message;
        }
        let result = result.with(3, &*state);
        let envelope = Message::default().with(1, format!("{TYPE}StateChangeResult").as_str()).with(2, &result);
        let whole = Message::default().with(1, &envelope).with(2, "service");
        [b"x-payload:".as_slice(), &whole.write()].concat()
    }
}

fn read_frame(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut head = [0; 2];
    stream.read_exact(&mut head[..1]).ok()?;
    let length = if head[0] & 2 != 0 {
        let mut length = [0; 8];
        stream.read_exact(&mut length).ok()?;
        u64::from_be_bytes(length) as usize
    } else {
        stream.read_exact(&mut head[1..]).ok()?;
        head[1].into()
    };
    let mut content = vec![0; length];
    stream.read_exact(&mut content).ok()?;
    Some((head[0], content))
}

fn write_frame(stream: &mut TcpStream, flags: u8, content: &[u8]) {
    let mut frame = if content.len() < 256 { vec![flags, content.len() as u8] } else { vec![flags | 2] };
    if content.len() >= 256 {
        frame.extend((content.len() as u64).to_be_bytes());
    }
    frame.extend(content);
    stream.write_all(&frame).unwrap();
}

/// Starts a service and returns its address.
fn start(service: &Arc<Mutex<Service>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("tcp://{}", listener.local_addr().unwrap());
    let service = service.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut greeting = [0; 64];
            stream.read_exact(&mut greeting).unwrap();
            assert_eq!(
                (greeting[0], greeting[9], greeting[10], &greeting[12..17]),
                (0xff, 0x7f, 3, b"NULL\0".as_slice())
            );
            // The real one has version 3.1.
            greeting[11] = 1;
            stream.write_all(&greeting).unwrap();
            let (flags, ready) = read_frame(&mut stream).unwrap();
            assert!(flags == 4 && ready.starts_with(b"\x05READY\x0bSocket-Type\0\0\0\x03REQ"));
            write_frame(&mut stream, 4, b"\x05READY\x0bSocket-Type\0\0\0\x03REP");
            while let Some((flags, first)) = read_frame(&mut stream) {
                assert!(flags == 1 && first.is_empty());
                let mut parts = Vec::new();
                loop {
                    let (flags, part) = read_frame(&mut stream).unwrap();
                    parts.push(part);
                    if flags & 1 == 0 {
                        break;
                    }
                }
                let answer = service.lock().unwrap().answer(&parts);
                write_frame(&mut stream, 1, b"");
                write_frame(&mut stream, 0, &answer);
            }
        }
    });
    address
}

fn service(state: Option<Message>) -> (Arc<Mutex<Service>>, String) {
    let service = Arc::new(Mutex::new(Service { state, ..Default::default() }));
    let address = start(&service);
    (service, address)
}

fn asked(service: &Mutex<Service>) -> Vec<String> {
    std::mem::take(&mut service.lock().unwrap().asked)
}

/// A profile that has everything as it is in [`state`].
fn profile() -> HeadsetProfile {
    let mut profile = HeadsetProfile::default();
    profile.sound.equalizer = SoundEqualizer::Mode;
    profile.sound.normalization.level = 40;
    (profile.sound.bass_boost.level, profile.sound.voice_clarity.level) = (0, 0);
    profile
}

#[test]
fn nothing_is_sent_when_it_is_set_already() {
    let (service, address) = service(Some(state()));
    Client::connect(&address).unwrap().apply(&Sound::of(&profile(), ""), None).unwrap();
    assert_eq!(asked(&service), ["Register"]);
    assert_eq!(service.lock().unwrap().state, Some(state()));
}

#[test]
fn changes_arrive_and_the_rest_stays() {
    let (service, address) = service(Some(state()));
    let mut profile = profile();
    profile.sound.equalizer = SoundEqualizer::Custom;
    profile.sound.bands = [-12, 0, 0, 0, 0, 0, 0, 0, 0, 12];
    profile.sound.bass_boost = Level { on: true, level: 70 };
    profile.sound.normalization = Level { on: true, level: 40 };
    let mut client = Client::connect(&address).unwrap();
    client.apply(&Sound::of(&profile, ""), None).unwrap();
    assert_eq!(asked(&service), ["Register", "State"]);
    let now = service.lock().unwrap().state.clone().unwrap();
    assert_eq!((now.number(1), now.text(5)), (20, "Game Mode".into()));
    let gains = now.doubles(6);
    assert_eq!((gains.len(), gains[0], gains[1], gains[4], gains[30]), (31, 0.0, -12.0, 0.0, 12.0));
    assert!(now.is_on(17) && now.is_on(9) && !now.is_on(18));
    assert_eq!((now.double(13), now.double(10)), (70.0, 40.0));
    assert_eq!((now.text(99), now.message(12)), ("something new".into(), state().message(12)));

    // The same once more is no change.
    client.apply(&Sound::of(&profile, ""), None).unwrap();
    assert_eq!(asked(&service), [""; 0]);
}

#[test]
fn a_program_can_have_its_own_mode() {
    let (service, address) = service(Some(state()));
    let mut profile = profile();
    profile.surround.programs.insert("VLC.exe".into(), "Cinema Mode".into());
    let mut client = Client::connect(&address).unwrap();
    client.apply(&Sound::of(&profile, "vlc.exe"), None).unwrap();
    // The equalizer is that of the mode.
    assert_eq!(asked(&service), ["Register", "SetPreset"]);
    let now = service.lock().unwrap().state.clone().unwrap();
    assert_eq!((now.text(5), now.doubles(6)[0]), ("Cinema Mode".into(), 2.5));

    // The service would not know this mode without surround.
    profile.surround.on = false;
    client.apply(&Sound::of(&profile, ""), Some(&[1.0; 31])).unwrap();
    assert_eq!(asked(&service), ["State"]);
    let now = service.lock().unwrap().state.clone().unwrap();
    assert_eq!((now.text(5), now.is_on(2), now.doubles(6)[30]), ("Cinema Mode".into(), false, 1.0));

    // With the usual equalizer again, although the mode is the same.
    profile.surround.on = true;
    client.apply(&Sound::of(&profile, "vlc.exe"), Some(&[2.5; 31])).unwrap();
    client.apply(&Sound::of(&profile, "vlc.exe"), Some(&[3.0; 31])).unwrap();
    assert_eq!(asked(&service), ["SetPreset", "State"]);
    let now = service.lock().unwrap().state.clone().unwrap();
    assert_eq!((now.text(5), now.is_on(2), now.doubles(6)[30]), ("Cinema Mode".into(), true, 3.0));
}

#[test]
fn it_tries_again_when_somebody_else_was_faster() {
    let (service, address) = service(Some(state()));
    let mut profile = profile();
    profile.sound.voice_clarity = Level { on: true, level: 30 };
    let mut client = Client::connect(&address).unwrap();
    service.lock().unwrap().disturbed = 2;
    client.apply(&Sound::of(&profile, ""), None).unwrap();
    assert_eq!(asked(&service), ["Register", "State", "Register", "State", "Register", "State"]);
    assert_eq!(service.lock().unwrap().state.as_ref().unwrap().double(14), 30.0);

    // It does not do that for ever.
    service.lock().unwrap().disturbed = 100;
    profile.sound.voice_clarity.level = 31;
    let problem = client.apply(&Sound::of(&profile, ""), None).unwrap_err();
    assert!(problem.contains("keeps changing"), "{problem}");
}

#[test]
fn problems_come_back_as_text() {
    let (_service, address) = service(None);
    let problem = Client::connect(&address).err().unwrap();
    assert!(problem.starts_with("THX: Cannot get state for current device"), "{problem}");

    let (_service, address) = service(Some(state()));
    let mut profile = profile();
    profile.surround.mode = "No Such Mode".into();
    let problem = Client::connect(&address).unwrap().apply(&Sound::of(&profile, ""), None).unwrap_err();
    assert_eq!(problem, "THX: Failed to retrieve preset");
}

#[test]
fn a_service_that_hangs_does_not_stop_the_program() {
    // Windows takes the connection, but nobody ever answers.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let start = Instant::now();
    let problem = Client::connect(&format!("tcp://{}", listener.local_addr().unwrap())).err().unwrap();
    assert_eq!(problem, "The THX service does not answer");
    assert!(start.elapsed() < Duration::from_secs(10));
    // It never leaves the PC.
    assert!(Client::connect("tcp://192.0.2.1:80").is_err());
    assert!(Client::connect("elsewhere").is_err());
}

#[test]
fn messages_keep_what_they_do_not_know() {
    // A number, eight bytes, a text, and four bytes, with a field that comes twice.
    let bytes = [8, 0x96, 1, 0x11, 0, 0, 0, 0, 0, 0, 0xf0, 0x3f, 0x1a, 2, b'h', b'i', 0x25, 1, 2, 3, 4, 8, 5];
    let message = Message::read(&bytes).unwrap();
    assert_eq!((message.number(1), message.double(2), message.text(3)), (5, 1.0, "hi".into()));
    assert_eq!(message.write(), bytes);
    let message = message.with(1, 7);
    assert_eq!(message.write()[..2], [8, 7]);
    assert_eq!(message.write().len(), bytes.len() - 3);
    // Numbers may come one by one.
    let one = Message::default().with(6, 1.0);
    let both = [one.write(), Message::default().with(6, Value::from([2.0, 3.0].as_slice())).write()].concat();
    assert_eq!(Message::read(&both).unwrap().doubles(6), [1.0, 2.0, 3.0]);
    for broken in [&bytes[..2], &bytes[..9], &bytes[..14], &[0x0f]] {
        assert_eq!(Message::read(broken), None);
    }
}
