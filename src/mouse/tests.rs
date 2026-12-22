use std::cell::RefCell;

use super::*;
use crate::action::{Click, Dpi, Media, Play, Shortcut};
use crate::devices::MICE;
use crate::keys::Keys;
use crate::settings::Lift;

/// A stand-in that keeps what it is told, as the real one does.
struct Mouse {
    has: RefCell<HashMap<(u8, u8), Vec<u8>>>,
    buttons: RefCell<HashMap<[u8; 3], Vec<u8>>>,
    stages: RefCell<HashMap<u8, Vec<u8>>>,
    /// Everything that was changed, in order.
    orders: RefCell<Vec<(Command, Vec<u8>)>>,
    asleep_after: RefCell<Option<usize>>,
}

/// What each button of the author's mouse did, as Synapse had set it: the button, the layer and the function.
const BUTTONS: [(u8, u8, [u8; 7]); 16] = [
    (1, 0, [1, 1, 1, 0, 0, 0, 0]),
    (2, 0, [1, 1, 2, 0, 0, 0, 0]),
    (3, 0, [1, 1, 3, 0, 0, 0, 0]),
    (4, 0, [0, 0, 0, 0, 0, 0, 0]),
    (5, 0, [12, 1, 1, 0, 0, 0, 0]),
    (96, 0, [6, 1, 6, 0, 0, 0, 0]),
    (9, 0, [1, 1, 9, 0, 0, 0, 0]),
    (10, 0, [1, 1, 10, 0, 0, 0, 0]),
    (1, 1, [14, 3, 1, 0, 50, 0, 0]),
    (2, 1, [14, 3, 2, 0, 50, 0, 0]),
    (3, 1, [0, 0, 0, 0, 0, 0, 0]),
    (4, 1, [1, 1, 4, 0, 0, 0, 0]),
    (5, 1, [12, 1, 1, 0, 0, 0, 0]),
    (96, 1, [0, 0, 0, 0, 0, 0, 0]),
    (9, 1, [1, 1, 104, 0, 0, 0, 0]),
    (10, 1, [1, 1, 105, 0, 0, 0, 0]),
];

impl Mouse {
    /// As Synapse left the author's.
    fn new() -> Self {
        let mut has = HashMap::new();
        has.insert((0x00, 0x01), vec![1, 1]);
        has.insert((0x00, 0x04), vec![3, 0]);
        has.insert((0x00, 0x05), vec![1]);
        has.insert((0x04, 0x05), vec![0, 2, 188, 2, 188, 0, 0]);
        has.insert((0x07, 0x01), vec![13]);
        has.insert((0x07, 0x03), vec![1, 44]);
        has.insert((0x0b, 0x03), vec![0, 4, 0]);
        has.insert((0x0b, 0x0b), vec![0, 4, 0, 0]);
        let (mut buttons, mut stages) = (HashMap::new(), HashMap::new());
        for memory in [NOW, STORED] {
            for (button, layer, function) in BUTTONS {
                buttons.insert([memory, button, layer], function.to_vec());
            }
            stages.insert(
                memory,
                vec![memory, 2, 3, 1, 1, 244, 1, 244, 0, 0, 2, 2, 188, 2, 188, 0, 0, 3, 3, 132, 3, 132, 0, 0],
            );
        }
        Self {
            has: RefCell::new(has),
            buttons: RefCell::new(buttons),
            stages: RefCell::new(stages),
            orders: RefCell::default(),
            asleep_after: RefCell::default(),
        }
    }

    fn orders(&self) -> Vec<(Command, Vec<u8>)> {
        self.orders.take()
    }
}

impl Ask for Mouse {
    fn ask(&self, command: Command, content: &[u8]) -> std::result::Result<Vec<u8>, Trouble> {
        if let Some(left) = self.asleep_after.borrow_mut().as_mut() {
            *left = left.checked_sub(1).ok_or(Trouble::Asleep)?;
        }
        assert!(usize::from(command.size) >= content.len(), "{command:?} is too short for {content:?}");
        let (group, id, is_question) = (command.class, command.id & 0x7f, command.id & 0x80 != 0);
        if !is_question {
            self.orders.borrow_mut().push((command, content.to_vec()));
        }
        let mut answer = match (group, id) {
            (0x02, 0x0c) => {
                let place = [content[0], content[1], content[2]];
                if !is_question {
                    self.buttons.borrow_mut().insert(place, content[3..].to_vec());
                }
                // The third byte is not reliable on the real one.
                [&[content[0], content[1], 1], self.buttons.borrow()[&place].as_slice()].concat()
            }
            (0x04, 0x06) => {
                if !is_question {
                    self.stages.borrow_mut().insert(content[0], content.to_vec());
                }
                self.stages.borrow()[&content[0]].clone()
            }
            _ => {
                if !is_question {
                    self.has.borrow_mut().insert((group, id), content.to_vec());
                }
                self.has.borrow().get(&(group, id)).cloned().ok_or(Trouble::Refused(5))?
            }
        };
        answer.resize(80, 0);
        Ok(answer)
    }
}

fn model() -> &'static MouseModel {
    &MICE[0]
}

/// The profile that belongs to [`BUTTONS`].
fn profile() -> MouseProfile {
    let mut profile = MouseProfile { dpi: vec![500, 700, 900], stage: 2, ..Default::default() };
    profile.buttons.insert("back".into(), Action::Off);
    profile.buttons.insert("forward".into(), Action::Hypershift);
    for (button, click) in [("left", Click::Left), ("right", Click::Right)] {
        profile.hypershift.insert(button.into(), Action::TurboClick { button: click, per_second: 20 });
    }
    profile.hypershift.insert("wheel".into(), Action::Off);
    profile.hypershift.insert("dpi".into(), Action::Off);
    profile.hypershift.insert("wheel-up".into(), Action::Click(Click::ScrollLeft));
    profile.hypershift.insert("wheel-down".into(), Action::Click(Click::ScrollRight));
    profile
}

#[test]
fn nothing_is_sent_when_the_mouse_has_it_already() {
    let (mouse, mut known) = (Mouse::new(), Known::new());
    for memory in [NOW, STORED] {
        assert_eq!(apply(&mouse, &wanted(model(), &profile(), memory, true, None), &mut known), Ok(0));
    }
    let others = [Setting::polling(1000), Setting::sleep(5), Setting::low_battery(5)];
    assert_eq!(apply(&mouse, &others, &mut known), Ok(0));
    assert_eq!(mouse.orders(), []);
    // Only Synapse needs the other mode.
    assert_eq!(apply(&mouse, &[Setting::normal_mode()], &mut known), Ok(1));
    assert_eq!(mouse.orders(), [(razer::SET_MODE, vec![0, 0])]);
}

#[test]
fn only_what_differs_is_sent() {
    let (mouse, mut known) = (Mouse::new(), Known::new());
    let mut profile = profile();
    assert_eq!(apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut known), Ok(0));
    profile.buttons.insert("back".into(), Action::Key("Ctrl+Shift+A".parse().unwrap()));
    assert_eq!(apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut known), Ok(1));
    assert_eq!(mouse.orders(), [(razer::SET_BUTTON, vec![0, 4, 0, 2, 2, 3, 4, 0, 0, 0])]);
    assert_eq!(apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut known), Ok(0));

    profile.dpi = vec![800, 16000];
    profile.stage = 1;
    assert_eq!(apply(&mouse, &wanted(model(), &profile, STORED, true, None), &mut known), Ok(2));
    let orders = mouse.orders();
    assert_eq!(orders[0], (razer::SET_BUTTON, vec![1, 4, 0, 2, 2, 3, 4, 0, 0, 0]));
    let stages = vec![1, 1, 2, 1, 3, 32, 3, 32, 0, 0, 2, 62, 128, 62, 128, 0, 0];
    assert_eq!(orders[1], (Command { size: 17, class: 4, id: 6 }, stages));
}

#[test]
fn a_step_that_somebody_chose_stays() {
    let (mouse, mut known) = (Mouse::new(), Known::new());
    let mut other = profile();
    other.stage = 3;
    assert_eq!(apply(&mouse, &wanted(model(), &other, NOW, false, None), &mut known), Ok(0));
    // Another profile may start with another step.
    known.clear();
    assert_eq!(apply(&mouse, &wanted(model(), &other, NOW, true, None), &mut known), Ok(1));
    assert_eq!(mouse.orders()[0].1[..3], [0, 3, 3]);
}

#[test]
fn it_goes_on_where_it_stopped_when_the_mouse_was_asleep() {
    let (mouse, mut known) = (Mouse::new(), Known::new());
    let mut profile = profile();
    profile.buttons.clear();
    mouse.asleep_after.replace(Some(6));
    assert_eq!(apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut known), Err(Trouble::Asleep));
    mouse.asleep_after.replace(None);
    assert_eq!(apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut known), Ok(3));
    let sent: Vec<_> = mouse.orders().iter().map(|(_, content)| content[..6].to_vec()).collect();
    assert_eq!(sent, [[0, 4, 0, 1, 1, 4], [0, 5, 0, 1, 1, 5], [0, 5, 1, 1, 1, 5]]);
}

#[test]
fn what_the_mouse_does_can_be_taken_over() {
    let taken = read(&Mouse::new(), model()).unwrap();
    assert_eq!((taken.sleep_after, taken.low_battery, taken.profiles.len()), (5, 5, 1));
    // Hypershift does not need to be in the second layer as well.
    let mut found = taken.profiles[0].clone();
    assert_eq!(found.hypershift.remove("forward"), Some(Action::Hypershift));
    assert_eq!(found, profile());
}

#[test]
fn each_action_has_its_message() {
    let function = |action: Action| match action.doer() {
        Doer::Mouse(function) => Some((function.kind, function.data[..usize::from(function.size)].to_vec())),
        Doer::Computer => None,
    };
    let keys = |text: &str| text.parse::<Keys>().unwrap();
    assert_eq!(function(Action::Off), Some((0, vec![])));
    assert_eq!(function(Action::Click(Click::Back)), Some((1, vec![4])));
    assert_eq!(function(Action::Click(Click::Double)), Some((11, vec![1])));
    assert_eq!(function(Action::TurboClick { button: Click::Left, per_second: 7 }), Some((14, vec![1, 0, 142])));
    assert_eq!(function(Action::Key(keys("Alt+Tab"))), Some((2, vec![4, 0x2b])));
    assert_eq!(function(Action::Key(keys("RCtrl"))), Some((2, vec![16, 0])));
    assert_eq!(function(Action::TurboKey { keys: keys("Win+D"), per_second: 1 }), Some((13, vec![8, 7, 3, 232])));
    assert_eq!(function(Action::Media(Media::VolumeUp)), Some((10, vec![0, 0xe9])));
    assert_eq!(function(Action::Media(Media::Calculator)), Some((10, vec![1, 0x92])));
    assert_eq!(function(Action::Windows(Shortcut::SwitchApps)), Some((2, vec![4, 0x2b])));
    assert_eq!(function(Action::Dpi(Dpi::Clutch(400))), Some((6, vec![5, 1, 144, 1, 144])));
    assert_eq!(function(Action::Dpi(Dpi::Stage(3))), Some((6, vec![3, 3])));
    assert_eq!(function(Action::Hypershift), Some((12, vec![1])));
    assert_eq!(function(Action::Macro { name: "a".into(), play: Play::Once }), None);

    // Those that the mouse does can also be read back.
    let actions = [
        Action::Off,
        Action::Click(Click::ScrollLeft),
        Action::Click(Click::Double),
        Action::TurboClick { button: Click::Right, per_second: 20 },
        Action::Key(keys("Ctrl+Shift+F13")),
        Action::Key(keys("Shift")),
        Action::TurboKey { keys: keys("Space"), per_second: 10 },
        Action::Media(Media::Mute),
        Action::Dpi(Dpi::Up),
        Action::Dpi(Dpi::CycleDown),
        Action::Dpi(Dpi::Clutch(16000)),
        Action::Hypershift,
    ];
    for action in actions {
        let Doer::Mouse(function) = action.doer() else { panic!("{action:?}") };
        assert_eq!(Action::of(function), Some(action));
    }
}

#[test]
fn buttons_that_need_the_pc_send_a_number() {
    let mut profile = MouseProfile::default();
    let text = Action::Text("Hello".into());
    profile.buttons.insert("back".into(), text.clone());
    profile.hypershift.insert("left".into(), text);
    let (mouse, mut known) = (Mouse::new(), Known::new());
    apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut known).unwrap();
    // The back button is the sixth in the list, and the left one the first.
    assert_eq!(mouse.buttons.borrow()[&[0, 4, 0]], [10, 2, 1, 0x15, 0, 0, 0]);
    assert_eq!(mouse.buttons.borrow()[&[0, 1, 1]], [10, 2, 1, 0x30, 0, 0, 0]);
}

#[test]
fn there_is_always_a_left_click() {
    let left = &model().buttons[0];
    let mut profile = MouseProfile::default();
    profile.buttons.insert("left".into(), Action::Off);
    assert_eq!(profile.action(model(), left, false), Action::Click(Click::Left));
    // It may be on another button.
    profile.buttons.insert("right".into(), Action::Click(Click::Left));
    assert_eq!(profile.action(model(), left, false), Action::Off);
}

#[test]
fn the_button_for_hypershift_is_the_same_in_both_layers() {
    let mut profile = MouseProfile::default();
    profile.buttons.insert("back".into(), Action::Hypershift);
    profile.hypershift.insert("back".into(), Action::Off);
    let back = model().button("back").unwrap();
    assert_eq!(profile.action(model(), back, true), Action::Hypershift);
}

#[test]
fn the_height_to_lift_it_has_two_messages() {
    let (mouse, mut known) = (Mouse::new(), Known::new());
    let lift = Setting::lift(4, Lift::HighLow.code().unwrap());
    assert_eq!(apply(&mouse, &lift, &mut known), Ok(1));
    assert_eq!(mouse.orders(), [(razer::SET_LIFT, vec![0, 4, 2, 1])]);
    assert_eq!(Lift::Unchanged.code(), None);
}

/// A mouse whose back button is for changing the sensitivity with the wheel.
fn keeper() -> (Keeper, Receiver<host::Note>) {
    let mut settings = Settings::default();
    let mut profile = profile();
    profile.buttons.insert("back".into(), Action::Dpi(Dpi::Wheel));
    settings.mice.insert(model().id.into(), settings::Mouse { profiles: vec![profile], ..Default::default() });
    let ((own, notes), (host, told)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
    (Keeper::new(model(), (own, notes), host, Arc::new(Board::new(None)), Arc::new(settings)), told)
}

#[test]
fn the_wheel_changes_the_sensitivity_while_a_button_is_held() {
    let (mouse, (mut keeper, told)) = (Mouse::new(), keeper());
    let profile = keeper.profile().unwrap().clone();
    apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut keeper.known).unwrap();
    let back = host::code(5, false);
    assert_eq!(button_of(model(), back).unwrap().0.id, "back");
    mouse.orders();

    keeper.compare(vec![back]);
    keeper.turn(&mouse).unwrap();
    let wheel = |code: u16| vec![0, 0, 0, 10, 2, (code >> 8) as u8, code as u8, 0, 0, 0];
    let mut expected = [wheel(host::TURN_UP), wheel(host::TURN_DOWN)];
    (expected[0][1], expected[1][1]) = (9, 10);
    assert_eq!(mouse.orders(), expected.map(|content| (razer::SET_BUTTON, content)));

    // Two notches up, before there was time to tell the mouse.
    for pressed in [vec![back, host::TURN_UP], vec![back], vec![back, host::TURN_UP], vec![back]] {
        keeper.compare(pressed);
    }
    keeper.turn(&mouse).unwrap();
    assert_eq!(mouse.orders(), [(razer::SET_DPI, vec![0, 3, 32, 3, 32, 0, 0])]);
    keeper.compare(vec![back, host::TURN_DOWN]);
    keeper.turn(&mouse).unwrap();
    assert_eq!(mouse.orders(), [(razer::SET_DPI, vec![0, 2, 238, 2, 238, 0, 0])]);

    // The settings keep it, and the wheel scrolls again.
    keeper.compare(vec![]);
    let Ok(host::Note::Sensitivity { stage: 2, dpi: 750, .. }) = told.try_recv() else { panic!() };
    assert!(keeper.turn.is_none() && keeper.apply_at.is_some());
    apply(&mouse, &wanted(model(), &profile, NOW, false, None), &mut keeper.known).unwrap();
    assert_eq!(mouse.buttons.borrow()[&[0, 9, 0]], [1, 1, 9, 0, 0, 0, 0]);
    assert_eq!(mouse.buttons.borrow()[&[0, 10, 0]], [1, 1, 10, 0, 0, 0, 0]);
}

/// Tells it about changed settings, as the thread that follows the file does.
fn change(keeper: &mut Keeper, change: impl FnOnce(&mut settings::Mouse)) {
    let mut settings = Settings::clone(&keeper.settings);
    change(settings.mice.get_mut(model().id).unwrap());
    assert!(keeper.react(Note::Common(Event::Settings { settings: Arc::new(settings), trying: false })));
}

#[test]
fn a_step_that_somebody_chose_stays_when_other_things_change() {
    let (mouse, (mut keeper, _told)) = (Mouse::new(), keeper());
    keeper.apply_now(&mouse).unwrap();
    change(&mut keeper, |mouse| mouse.profiles[0].stage = 3);
    keeper.apply_now(&mouse).unwrap();
    assert_eq!(mouse.stages.borrow()[&NOW][1], 3);
    // The button of the mouse goes to another one, and later the settings do so again.
    mouse.stages.borrow_mut().get_mut(&NOW).unwrap()[1] = 1;
    change(&mut keeper, |mouse| _ = mouse.profiles[0].buttons.insert("back".into(), Action::Off));
    keeper.apply_now(&mouse).unwrap();
    assert_eq!(mouse.stages.borrow()[&NOW][1], 1);
    change(&mut keeper, |mouse| mouse.profiles[0].stage = 2);
    keeper.apply_now(&mouse).unwrap();
    assert_eq!(mouse.stages.borrow()[&NOW][1], 2);
}

#[test]
fn without_this_program_the_chosen_profile_counts() {
    let (mouse, (mut keeper, _told)) = (Mouse::new(), keeper());
    let game = MouseProfile { name: "Game".into(), programs: vec!["game.exe".into()], ..Default::default() };
    change(&mut keeper, |mouse| mouse.profiles.push(game));
    keeper.apply_now(&mouse).unwrap();
    keeper.react(Note::Common(Event::Program("Game.exe".into())));
    keeper.apply_now(&mouse).unwrap();
    assert_eq!(mouse.buttons.borrow()[&[NOW, 5, 0]], [1, 1, 5, 0, 0, 0, 0]);
    assert_eq!(mouse.buttons.borrow()[&[STORED, 5, 0]], [12, 1, 1, 0, 0, 0, 0]);
    (keeper.apply_at, keeper.store_at) = (None, None);

    keeper.prepare_to_stop();
    assert!(keeper.apply_at.is_some() && keeper.store_at.is_none());
    keeper.apply_now(&mouse).unwrap();
    assert_eq!(mouse.buttons.borrow()[&[NOW, 5, 0]], [12, 1, 1, 0, 0, 0, 0]);
}
