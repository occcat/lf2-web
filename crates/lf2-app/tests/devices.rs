//! Gamepads and the touch screen, used the way hosts report them: the ticks of the engine do the
//! rest. What a whole match looks like with them is in `room_rollback.rs`.

use lf2_app::devices::{Device, PAD_BACK, PAD_START};
use lf2_app::scenes::char_select::{CharSelectScene, SeatStep};
use lf2_app::scenes::net_lobby::{NetLobbyState, RoomCommand, RoomItem, RoomRow, RoomSeat};
use lf2_app::scenes::options::{device_box, key_box, SAVE_BUTTON};
use lf2_app::scenes::title::TitleScene;
use lf2_app::touch::TouchLayout;
use lf2_app::{HostCallbackEvent, Lf2App, OptionsSubstate, SceneId, TouchPhase};
use lf2_core::{CtrlAction, Edition, VirtualKey};
use lf2_render::{encode_bmp_24bpp_dims, Rect};
use lf2_testkit::synthetic::synthetic_vfs;

const FIREN: i32 = 7;
const FREEZE: i32 = 8;
const RUNNING: u32 = 9;

const SOUTH: u8 = 0;
const EAST: u8 = 1;
const WEST: u8 = 2;
const NORTH: u8 = 3;
const DOWN: u8 = 13;

fn app() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    app
}

fn fight() -> Lf2App {
    let mut app = app();
    app.quick_vs(FIREN, FREEZE, 0);
    assert!(app.in_battle());
    app
}

/// Presses and releases a button between two ticks.
fn tap(app: &mut Lf2App, pad: i32, button: u8) {
    app.pad_button(pad, button, true);
    app.pad_button(pad, button, false);
    app.step_one_tick();
}

fn press(app: &mut Lf2App, vk: u8) {
    app.send_vk_down(vk);
    app.send_vk_up(vk);
    app.step_one_tick();
}

fn click(app: &mut Lf2App, x: i32, y: i32) {
    for buttons in [1, 0] {
        app.set_mouse(x, y, buttons);
        app.step_one_tick();
    }
}

fn click_box(app: &mut Lf2App, area: Rect) {
    click(app, area.x + area.w / 2 + 1, area.y + area.h / 2);
}

fn frame(app: &Lf2App, slot: usize) -> u32 {
    app.world.pool.slots[slot].frame_id1
}

/// The ticks until `done`, which must not take long.
fn ticks_until(app: &mut Lf2App, done: impl Fn(&Lf2App) -> bool) -> usize {
    for tick in 0..60 {
        if done(app) {
            return tick;
        }
        app.step_one_tick();
    }
    panic!("nothing happened: {}", app.build_state_json());
}

#[test]
fn a_gamepad_goes_through_the_menus() {
    let mut app = app();
    app.connect_pad(0);
    // Start and the button for attacks confirm, Back and the one for defence go back.
    for (confirm, back) in [(PAD_START, PAD_BACK), (WEST, EAST)] {
        tap(&mut app, 0, confirm);
        assert_eq!(app.router.scene, SceneId::ModeSelect);
        tap(&mut app, 0, back);
        assert_eq!(app.router.scene, SceneId::Title);
    }
    tap(&mut app, 0, WEST);
    let row = app.router.mode_select.cursor;
    tap(&mut app, 0, DOWN);
    assert_eq!(app.router.mode_select.cursor, row + 1);
    // All the way is one step as well, for as long as it takes.
    app.pad_stick(0, 0.0, 1.0);
    for _ in 0..10 {
        app.step_one_tick();
    }
    assert_eq!(app.router.mode_select.cursor, row + 2);
    app.pad_stick(0, 0.0, -1.0);
    app.step_one_tick();
    app.pad_stick(0, 0.0, 0.0);
    tap(&mut app, 0, 12);
    assert_eq!(app.router.mode_select.cursor, row);
}

#[test]
fn every_gamepad_is_a_player_of_its_own() {
    let mut app = app();
    tap(&mut app, 0, PAD_START);
    tap(&mut app, 0, PAD_START);
    assert_eq!(app.router.scene, SceneId::CharSelect);
    let joined = |app: &Lf2App| app.router.char_select.slots.map(|slot| slot.joined);
    // Nobody has told about the second one before. It can also be a number that makes no sense.
    tap(&mut app, -9, WEST);
    assert_eq!(joined(&app)[..4], [false, true, false, false]);
    tap(&mut app, 0, WEST);
    assert_eq!(joined(&app)[..4], [true, true, false, false]);
    let chosen = |app: &Lf2App| app.router.char_select.slots.map(|slot| slot.roster_idx);
    let before = chosen(&app);
    app.pad_stick(-9, 1.0, 0.0);
    for _ in 0..10 {
        app.step_one_tick();
    }
    let after = chosen(&app);
    assert_eq!(before[0], after[0]);
    assert_ne!(before[1], after[1]);
    app.pad_stick(-9, 0.0, 0.0);
    // Both ways to go back leave only the seat of the one who does, and then the page.
    tap(&mut app, -9, EAST);
    assert_eq!(joined(&app)[..4], [true, false, false, false]);
    tap(&mut app, 0, PAD_BACK);
    assert_eq!(joined(&app)[..4], [false; 4]);
    tap(&mut app, 0, PAD_BACK);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
}

#[test]
fn a_gamepad_fights_beside_the_keyboard() {
    let mut app = fight();
    app.pad_stick(0, 1.0, 0.0);
    assert!(ticks_until(&mut app, |app| frame(app, 0) == RUNNING) <= 3);
    app.pad_stick(0, 0.0, 0.0);

    let mut app = fight();
    app.pad_stick(0, 0.6, 0.0);
    for _ in 0..30 {
        app.step_one_tick();
        assert_ne!(frame(&app, 0), RUNNING, "part of the way is walking");
    }
    app.pad_stick(0, 0.0, 0.0);
    for _ in 0..30 {
        app.step_one_tick();
    }
    let punches = |app: &Lf2App| (60..=69).contains(&frame(app, 0));
    tap(&mut app, 0, WEST);
    ticks_until(&mut app, punches);
    let mut app = fight();
    app.connect_pad(0);
    let attack = app.router.control_cfg.players[0].keys[CtrlAction::Attack as usize];
    press(&mut app, attack as u8);
    ticks_until(&mut app, punches);
}

#[test]
fn start_pauses_and_back_leaves_what_is_paused() {
    let mut app = fight();
    // In a match that goes on, Back must not end it by accident.
    let pressed = app.pad_button(0, PAD_BACK, true);
    assert_eq!(pressed, Some(VirtualKey::Escape));
    app.pad_button(0, PAD_BACK, false);
    for _ in 0..4 {
        app.step_one_tick();
    }
    assert!(app.in_battle() && !app.world.battle_paused);

    assert_eq!(app.pad_button(0, PAD_START, true), Some(VirtualKey::F1));
    app.pad_button(0, PAD_START, false);
    ticks_until(&mut app, |app| app.world.battle_paused);
    tap(&mut app, 0, PAD_START);
    ticks_until(&mut app, |app| !app.world.battle_paused);
    tap(&mut app, 0, PAD_START);
    ticks_until(&mut app, |app| app.world.battle_paused);
    tap(&mut app, 0, PAD_BACK);
    ticks_until(&mut app, |app| !app.in_battle());
}

#[test]
fn a_gamepad_that_is_pulled_out_lets_go_of_everything() {
    let mut app = fight();
    app.pad_stick(3, 1.0, 0.0);
    app.pad_button(3, EAST, true);
    app.pad_button(3, PAD_START, true);
    app.step_one_tick();
    app.disconnect_pad(3);
    app.step_one_tick();
    let input = &app.router.input;
    for action in lf2_app::devices::ACTIONS {
        assert!(!input.is_player_key_down(&app.router.control_cfg, 0, action));
    }
    assert!(!input.is_vk_down(VirtualKey::F1));
    // The next one takes its place.
    assert!(!app.router.input.devices.has_pad(0));
    app.connect_pad(8);
    assert!(app.router.input.devices.has_pad(0));
}

#[test]
fn what_makes_no_sense_changes_nothing() {
    let mut app = fight();
    app.disconnect_pad(1);
    for id in [i32::MIN, -1, 0, 1, 2, 3, i32::MAX] {
        app.connect_pad(id);
        for button in [16, 17, 200, 255] {
            assert_eq!(app.pad_button(id, button, true), None);
        }
        for (x, y) in [
            (f32::NAN, 1.0),
            (f32::INFINITY, f32::NEG_INFINITY),
            (1e30, -1e30),
        ] {
            app.pad_stick(id, x, y);
            app.step_one_tick();
        }
        app.pad_stick(id, 0.0, 0.0);
    }
    assert_eq!(app.router.input.devices.pad_places(), 4);
    for (player, action) in [(4, 1), (usize::MAX, 1), (0, 0), (0, 8), (0, usize::MAX)] {
        app.player_action(player, action, true);
    }
    for finger in 0..40 {
        app.touch(finger, TouchPhase::Down, f32::NAN, 1.0);
        app.touch(finger, TouchPhase::Down, 1e30, -1e30);
        app.touch(finger + 100, TouchPhase::Up, 5.0, 5.0);
    }
    app.step_one_tick();
    assert!(app.in_battle());
}

/// Only the hosts know these buttons, so the settings of the keys have no say.
#[test]
fn a_host_can_press_the_actions_of_any_player() {
    let mut app = fight();
    for player in 0..4 {
        for action in lf2_app::devices::ACTIONS {
            let is_down = |app: &Lf2App| {
                let input = &app.router.input;
                let players = [0, 1, 2, 3];
                players
                    .map(|player| input.is_player_key_down(&app.router.control_cfg, player, action))
            };
            app.player_action(player, action as usize, true);
            assert_eq!(is_down(&app), [0, 1, 2, 3].map(|other| other == player));
            app.player_action(player, action as usize, false);
            app.step_one_tick();
            assert_eq!(is_down(&app), [false; 4]);
        }
    }
}

fn open_controls(app: &mut Lf2App) {
    let layout = TitleScene::layout(app.edition());
    click(app, 400, layout.hit_base_y + 2 * layout.hit_step_y + 5);
    assert_eq!(app.router.scene, SceneId::Options);
    assert_eq!(
        app.router.options.substate,
        OptionsSubstate::ControlSettings
    );
}

fn saved_text(app: &mut Lf2App) -> String {
    let events = app.drain_host_events().into_iter();
    let mut saved = events.filter_map(|event| match event {
        HostCallbackEvent::ControlsSaved { text, .. } => Some(text),
        _ => None,
    });
    saved.next().expect("the host is told")
}

#[test]
fn a_gamepad_is_chosen_changed_and_saved() {
    let mut app = app();
    app.connect_pad(0);
    open_controls(&mut app);
    let device = |app: &Lf2App, player: usize| Device::of(&app.router.options.cfg.players[player]);
    // Both halves of the box go around, in opposite directions.
    let area = device_box(1);
    assert_eq!(device(&app, 1), Device::Keyboard);
    click(&mut app, area.x + area.w - 2, area.y + 2);
    assert_eq!(device(&app, 1), Device::Pad(0));
    click(&mut app, area.x + area.w - 2, area.y + 2);
    assert_eq!(device(&app, 1), Device::Keyboard);
    click(&mut app, area.x + 1, area.y + 2);
    assert_eq!(device(&app, 1), Device::Pad(0));
    // There is only one of it.
    click_box(&mut app, device_box(0));
    assert_eq!(
        [0, 1].map(|player| device(&app, player)),
        [Device::Pad(0), Device::Keyboard]
    );

    // While the page waits for a button it takes it for nothing else, and no key either.
    let attack = key_box(0, 4);
    click_box(&mut app, attack);
    for _ in 0..3 {
        press(&mut app, b'U');
        tap(&mut app, 0, PAD_START);
        assert!(app.router.options.is_rebinding());
    }
    tap(&mut app, 0, PAD_BACK);
    assert!(!app.router.options.is_rebinding());
    assert_eq!(app.router.scene, SceneId::Options);
    click_box(&mut app, attack);
    tap(&mut app, 0, EAST);
    assert!(!app.router.options.is_rebinding());
    click_box(&mut app, key_box(0, 6));
    tap(&mut app, 0, NORTH);
    assert_eq!(app.router.scene, SceneId::Options);
    click_box(&mut app, SAVE_BUTTON);
    let text = saved_text(&mut app);

    // The next start of the game knows all of it. The keys of the keyboard are still there, for the
    // time when the gamepad is not.
    let mut later = self::app();
    assert!(later.restore_controls(&text));
    let keys = self::app().router.control_cfg.players[0].keys;
    assert_eq!(later.router.control_cfg.players[0].keys[1..8], keys[1..8]);
    assert!(later
        .router
        .input
        .devices
        .has_keyboard(&later.router.control_cfg, 0));
    later.quick_vs(FIREN, FREEZE, 0);
    later.connect_pad(0);
    let bits = |app: &mut Lf2App, button: u8| {
        app.pad_button(0, button, true);
        let (input, ctrl) = (&app.router.input, &app.router.control_cfg);
        let down = [CtrlAction::Attack, CtrlAction::Jump, CtrlAction::Defend];
        let down = down.map(|action| input.is_player_key_down(ctrl, 0, action));
        app.pad_button(0, button, false);
        app.step_one_tick();
        down
    };
    assert_eq!(bits(&mut later, EAST), [true, false, false]);
    assert_eq!(bits(&mut later, SOUTH), [false, true, false]);
    assert_eq!(bits(&mut later, NORTH), [false, false, true]);
    assert_eq!(bits(&mut later, WEST), [false; 3]);
    later.send_vk_down(keys[5] as u8);
    let (input, ctrl) = (&later.router.input, &later.router.control_cfg);
    assert!(!input.is_player_key_down(ctrl, 0, CtrlAction::Attack));
}

/// Whoever plays with the keyboard can choose its keys while a gamepad is lying on the sofa.
#[test]
fn a_gamepad_does_not_disturb_the_choice_of_a_key() {
    let mut app = app();
    app.connect_pad(0);
    open_controls(&mut app);
    click_box(&mut app, key_box(0, 4));
    for button in [WEST, EAST, PAD_START] {
        tap(&mut app, 0, button);
        assert!(app.router.options.is_rebinding());
    }
    press(&mut app, b'U');
    let shown = app.router.options.cfg.action_key(0, CtrlAction::Attack);
    assert_eq!(shown, i32::from(b'U'));
    // With nothing to wait for, the same button leaves the page.
    tap(&mut app, 0, EAST);
    assert_eq!(app.router.scene, SceneId::Title);
}

/// What the page shows about the keys follows the gamepad.
#[test]
fn hosts_learn_the_buttons_of_a_player_who_chose_a_gamepad() {
    let mut app = app();
    let attack = i64::from(app.router.control_cfg.players[0].keys[5]);
    let check = |app: &Lf2App, key: i64, devices: [&str; 4]| {
        let state: serde_json::Value = serde_json::from_str(&app.build_state_json()).unwrap();
        assert_eq!(state["playerKeys"][0][4], key);
        assert_eq!(state["playerDevices"], serde_json::json!(devices));
    };
    check(&app, attack, ["keyboard"; 4]);
    app.connect_pad(0);
    // The keyboard still works.
    check(&app, attack, ["keyboard"; 4]);
    let mut cfg = app.router.control_cfg.clone();
    Device::Pad(0).give_to(&mut cfg.players[0]);
    Device::Touch.give_to(&mut cfg.players[2]);
    assert!(app.restore_controls(&cfg.to_control_txt()));
    let pad = 1000 + i64::from(WEST);
    check(&app, pad, ["pad1", "keyboard", "keyboard", "keyboard"]);
    app.touch(1, TouchPhase::Down, 5.0, 5.0);
    check(&app, pad, ["pad1", "keyboard", "touch", "keyboard"]);
    app.disconnect_pad(0);
    check(&app, attack, ["keyboard", "keyboard", "touch", "keyboard"]);
}

/// A host may ask the system for all buttons again and again, and pass on all of them.
#[test]
fn telling_about_a_button_again_does_nothing() {
    let mut app = fight();
    let hold = |app: &mut Lf2App, button: u8| {
        for _ in 0..4 {
            app.pad_button(0, button, true);
            app.step_one_tick();
        }
        app.pad_button(0, button, false);
        app.step_one_tick();
    };
    hold(&mut app, PAD_START);
    assert!(app.world.battle_paused);
    hold(&mut app, PAD_START);
    assert!(!app.world.battle_paused);

    // The controls screen takes a button that it has waited for. It is not the one to leave with.
    let mut app = self::app();
    app.connect_pad(0);
    open_controls(&mut app);
    click_box(&mut app, device_box(0));
    click_box(&mut app, key_box(0, 4));
    hold(&mut app, EAST);
    assert!(!app.router.options.is_rebinding());
    assert_eq!(app.router.scene, SceneId::Options);
}

/// A phone that is held sideways.
struct Phone {
    app: Lf2App,
    layout: TouchLayout,
}

impl Phone {
    fn new(mut app: Lf2App) -> Self {
        app.set_touch_size(915.0, 412.0);
        let layout = *app.touch_layout();
        Self { app, layout }
    }

    fn touch(&mut self, finger: i64, phase: TouchPhase, (x, y): (f32, f32)) -> bool {
        self.app.touch(finger, phase, x, y)
    }

    fn tap(&mut self, at: (f32, f32)) -> bool {
        assert!(!self.touch(1, TouchPhase::Down, at));
        self.app.step_one_tick();
        let asks = self.touch(1, TouchPhase::Up, at);
        self.app.step_one_tick();
        asks
    }

    /// Where a point of the picture is.
    fn on_picture(&self, x: i32, y: i32) -> (f32, f32) {
        let picture = self.layout.picture;
        let scale = picture.w / 794.0;
        let at = |from: f32, at: i32| from + (at as f32 + 0.5) * scale;
        (at(picture.x, x), at(picture.y, y))
    }

    fn is_down(&self, action: CtrlAction) -> bool {
        let router = &self.app.router;
        router
            .input
            .is_player_key_down(&router.control_cfg, 0, action)
    }

    fn json(&mut self) -> serde_json::Value {
        serde_json::from_str(&self.app.touch_json(915.0, 412.0)).unwrap()
    }
}

fn middle(area: lf2_app::touch::Area) -> (f32, f32) {
    (area.x + area.w / 2.0, area.y + area.h / 2.0)
}

#[test]
fn a_finger_is_the_mouse_of_a_menu() {
    let mut phone = Phone::new(app());
    let title = TitleScene::layout(Edition::Vanilla);
    let first = phone.on_picture(400, title.hit_base_y + 5);
    assert!(!phone.tap(first));
    assert_eq!(phone.app.router.scene, SceneId::ModeSelect);
    // It does not keep pointing at something, or the next device could not choose anything else.
    assert!(phone.app.router.input.mouse_x < 0);
    // Shorter than a tick.
    let survival = phone.on_picture(400, 208 + 5);
    phone.touch(1, TouchPhase::Down, survival);
    phone.touch(1, TouchPhase::Up, survival);
    phone.app.step_one_tick();
    assert_eq!(phone.app.router.scene, SceneId::CharSelect);

    let back = middle(phone.layout.back);
    phone.tap(back);
    assert_eq!(phone.app.router.scene, SceneId::ModeSelect);
    // A finger that slides away has changed its mind.
    phone.touch(1, TouchPhase::Down, back);
    phone.touch(1, TouchPhase::Up, (400.0, 400.0));
    phone.app.step_one_tick();
    assert_eq!(phone.app.router.scene, SceneId::ModeSelect);
    let menu = middle(phone.layout.menu);
    assert!(phone.tap(menu));
    // Beside the picture there is nothing.
    phone.tap((60.0, 200.0));
    assert_eq!(phone.app.router.scene, SceneId::ModeSelect);
}

/// The next fighter is not on the page, so nobody can point to them.
#[test]
fn sliding_over_a_menu_is_a_direction() {
    let mut phone = Phone::new(app());
    tap(&mut phone.app, 0, PAD_START);
    tap(&mut phone.app, 0, PAD_START);
    assert_eq!(phone.app.router.scene, SceneId::CharSelect);
    let (x, y) = CharSelectScene::card_pos(0);
    let card = phone.on_picture(x + 60, y + 90);
    phone.tap(card);
    let slot = |phone: &Phone| phone.app.router.char_select.slots[0];
    assert!(slot(&phone).joined);
    let before = slot(&phone).roster_idx;
    let explains = |phone: &mut Phone| {
        assert_eq!(
            phone.json()["explainsSliding"],
            phone.app.touch_view().explains_sliding
        );
        phone.app.touch_view().explains_sliding
    };
    assert!(explains(&mut phone), "nobody has slid yet");
    // Back and forth, in one go. It ends where it began, but it is no click any more.
    let mut seen = Vec::new();
    phone.touch(1, TouchPhase::Down, card);
    for step in [10.0, 40.0, 50.0, 80.0, 40.0, 0.0] {
        phone.touch(1, TouchPhase::Move, (card.0 + step, card.1 + step / 4.0));
        phone.app.step_one_tick();
        seen.push(slot(&phone).roster_idx);
    }
    phone.touch(1, TouchPhase::Up, card);
    phone.app.step_one_tick();
    let (first, second) = (seen[1], seen[3]);
    assert!(
        before != first && first != second && second != before,
        "{seen:?}"
    );
    assert_eq!(seen, [before, first, first, second, first, before]);
    assert!(!explains(&mut phone), "the player knows now");
    let step = |phone: &Phone| phone.app.router.char_select.seat_step(0);
    assert_eq!(step(&phone), SeatStep::Fighter, "not confirmed");
    // The same place without sliding confirms, unless the system takes the finger away.
    phone.touch(1, TouchPhase::Down, card);
    phone.touch(1, TouchPhase::Cancel, card);
    phone.app.step_one_tick();
    assert_eq!(step(&phone), SeatStep::Fighter);
    phone.tap(card);
    assert_eq!(step(&phone), SeatStep::Team);
}

/// It would stay where the finger was last, which says nothing.
/// The lines of a room are lower than a finger is wide.
#[test]
fn a_finger_finds_the_right_line_of_a_room() {
    let mut phone = Phone::new(app());
    phone.app.router.scene = SceneId::NetLobby;
    let lobby = &mut phone.app.router.net_lobby;
    lobby.show_room();
    let row = |item, adjustable| RoomRow {
        item,
        label: "Label".into(),
        value: "Value".into(),
        adjustable,
        locked: false,
    };
    let is_mine = true;
    lobby.room.seats = vec![RoomSeat {
        is_mine,
        ..RoomSeat::default()
    }];
    lobby.room.rows = vec![
        row(RoomItem::Fighter, true),
        row(RoomItem::Ready, false),
        row(RoomItem::Leave, false),
        row(RoomItem::Mode, true),
        row(RoomItem::Map, true),
    ];
    let cursor = |phone: &Phone| phone.app.router.net_lobby.room.cursor;
    let commands = |phone: &mut Phone| -> Vec<RoomCommand> {
        let events = std::mem::take(&mut phone.app.host_events).into_iter();
        let commands = events.filter_map(|event| match event {
            HostCallbackEvent::Room(command) => Some(command),
            _ => None,
        });
        commands.collect()
    };
    let adjust = |item, step| RoomCommand::Adjust { item, step };

    // It comes down on the line below, which one can see, and moves up a bit.
    let (ready, leave) = (phone.on_picture(60, 489), phone.on_picture(60, 502));
    phone.touch(1, TouchPhase::Down, leave);
    phone.app.step_one_tick();
    assert_eq!(cursor(&phone), Some(RoomItem::Leave));
    phone.touch(1, TouchPhase::Move, ready);
    phone.app.step_one_tick();
    assert_eq!(cursor(&phone), Some(RoomItem::Ready));
    assert_eq!(commands(&mut phone), []);
    phone.touch(1, TouchPhase::Up, ready);
    phone.app.step_one_tick();
    let chosen = RoomCommand::Choose(RoomItem::Ready);
    assert_eq!(commands(&mut phone), [chosen]);

    // Sliding sideways changes the line that the finger came from. Up and down does nothing there.
    let (x, y) = phone.on_picture(240, 502);
    phone.touch(1, TouchPhase::Down, (x, y));
    phone.app.step_one_tick();
    for to in [(x + 40.0, y), (x + 40.0, y - 50.0), (x + 80.0, y - 50.0)] {
        phone.touch(1, TouchPhase::Move, to);
        phone.app.step_one_tick();
    }
    phone.touch(1, TouchPhase::Up, (x + 80.0, y - 50.0));
    phone.app.step_one_tick();
    let map = adjust(RoomItem::Map, 1);
    assert_eq!(commands(&mut phone), [map.clone(), map]);

    // The own picture is the way to the next fighter, and to the one before.
    let (left, top) = CharSelectScene::card_pos(0);
    for (x, step) in [(100, 1), (20, -1)] {
        let face = phone.on_picture(left + x, top + 20);
        phone.tap(face);
        assert_eq!(commands(&mut phone), [adjust(RoomItem::Fighter, step)]);
    }
    let back = middle(phone.layout.back);
    phone.tap(back);
    assert_eq!(commands(&mut phone), [RoomCommand::Leave]);
    assert!(phone.app.touch_view().has_back);
    // Where there is nothing beside the picture, the button would be on the line for being ready.
    phone.app.set_touch_size(1024.0, 768.0);
    assert!(!phone.app.touch_view().has_back);
    phone.app.router.net_lobby.state = NetLobbyState::RoomCodeInput;
    assert!(phone.app.touch_view().has_back);
}

#[test]
fn a_finger_types_the_number_of_a_room() {
    let mut phone = Phone::new(app());
    phone.app.router.scene = SceneId::NetLobby;
    phone.app.router.net_lobby.state = NetLobbyState::RoomCodeInput;
    // The first two rows of keys.
    for (x, y) in [(247, 379), (307, 379), (487, 443)] {
        let key = phone.on_picture(x, y);
        phone.tap(key);
    }
    assert_eq!(phone.app.router.net_lobby.room_code, "120");
    // It comes down on one key and goes to the next. That is not a step to the side.
    let direct = phone.app.router.net_lobby.direct;
    phone.touch(1, TouchPhase::Down, phone.on_picture(247, 379));
    phone.touch(1, TouchPhase::Move, phone.on_picture(367, 379));
    phone.touch(1, TouchPhase::Up, phone.on_picture(367, 379));
    phone.app.step_one_tick();
    let lobby = &phone.app.router.net_lobby;
    assert_eq!((lobby.room_code.as_str(), lobby.direct), ("1203", direct));
    let back = middle(phone.layout.back);
    phone.tap(back);
    assert_eq!(
        phone.app.router.net_lobby.state,
        NetLobbyState::RoomServerInput
    );
}

#[test]
fn a_finger_has_no_cursor() {
    let mut app = app();
    let cursor = encode_bmp_24bpp_dims(16, 16, &[255; 16 * 16 * 4]).unwrap();
    app.vfs.write_file("data/ui/LF2_CURSOR.bmp", cursor);
    let mut phone = Phone::new(app);
    let drawn = |phone: &mut Phone| {
        phone.app.step_one_tick();
        phone.app.render();
        phone.app.renderer.commands().len()
    };
    phone.app.set_mouse(300, 20, 0);
    let with_cursor = drawn(&mut phone);
    let same = phone.on_picture(300, 20);
    phone.touch(1, TouchPhase::Down, same);
    assert_eq!(drawn(&mut phone), with_cursor - 1);
    phone.touch(1, TouchPhase::Up, same);
    assert_eq!(drawn(&mut phone), with_cursor - 1);
}

#[test]
fn several_fingers_fight() {
    let mut phone = Phone::new(fight());
    let stick = phone.layout.stick;
    let keys = phone.layout.keys.map(|key| (key.x, key.y));
    phone.touch(1, TouchPhase::Down, (stick.x + 0.5 * stick.r, stick.y));
    phone.touch(2, TouchPhase::Down, keys[0]);
    let down = |phone: &Phone| {
        let actions = [
            CtrlAction::Right,
            CtrlAction::Attack,
            CtrlAction::Jump,
            CtrlAction::Defend,
        ];
        actions.map(|action| phone.is_down(action))
    };
    assert_eq!(down(&phone), [true, true, false, false]);
    let json = phone.json();
    assert_eq!(json["keys"][0]["down"], true);
    assert_eq!(json["keys"][1]["down"], false);
    assert_eq!(json["stick"]["running"], false);
    phone.app.step_one_tick();
    // From one key to the next without leaving the screen, and a third finger on top.
    phone.touch(2, TouchPhase::Move, keys[1]);
    phone.touch(3, TouchPhase::Down, keys[2]);
    assert_eq!(down(&phone), [true, false, true, true]);
    phone.app.step_one_tick();
    phone.touch(2, TouchPhase::Up, keys[1]);
    phone.touch(3, TouchPhase::Cancel, keys[2]);
    assert_eq!(down(&phone), [true, false, false, false]);
    // Two fingers on a key are one. It is up when both are gone.
    for finger in [4, 5] {
        phone.touch(finger, TouchPhase::Down, keys[0]);
    }
    phone.app.step_one_tick();
    phone.touch(4, TouchPhase::Up, keys[0]);
    assert!(phone.is_down(CtrlAction::Attack));
    phone.touch(5, TouchPhase::Up, keys[0]);
    assert!(!phone.is_down(CtrlAction::Attack));
    // The finger on the stick may be anywhere by now.
    phone.touch(1, TouchPhase::Move, (stick.x - 300.0, stick.y));
    assert!(phone.is_down(CtrlAction::Left) && !phone.is_down(CtrlAction::Right));
    let json = phone.json();
    assert_eq!(json["stick"]["running"], true);
    assert!((json["stick"]["dx"].as_f64().unwrap() + f64::from(stick.r)).abs() < 0.1);
    phone.app.release_fingers();
    phone.app.step_one_tick();
    assert!(!phone.is_down(CtrlAction::Left));
}

#[test]
fn a_screen_that_turns_has_no_fingers() {
    let mut phone = Phone::new(fight());
    let (stick, attack) = (phone.layout.stick, phone.layout.keys[0]);
    phone.touch(1, TouchPhase::Down, (stick.x + stick.r, stick.y));
    phone.touch(2, TouchPhase::Down, (attack.x, attack.y));
    phone.app.step_one_tick();
    // The same size is no news.
    assert_eq!(phone.json()["stick"]["running"], true);
    assert!(phone.is_down(CtrlAction::Attack));
    phone.app.touch_json(412.0, 915.0);
    for _ in 0..3 {
        phone.app.step_one_tick();
        phone.touch(1, TouchPhase::Move, (100.0, 700.0));
        assert!(!phone.is_down(CtrlAction::Right) && !phone.is_down(CtrlAction::Attack));
    }
    phone.touch(1, TouchPhase::Up, (100.0, 700.0));
    let stick = phone.app.touch_layout().stick;
    phone.touch(1, TouchPhase::Down, (stick.x + 0.5 * stick.r, stick.y));
    assert!(phone.is_down(CtrlAction::Right));
}

#[test]
fn a_host_with_something_else_to_do_takes_the_fingers_off() {
    let mut phone = Phone::new(fight());
    let (stick, attack) = (phone.layout.stick, phone.layout.keys[0]);
    phone.touch(1, TouchPhase::Down, (stick.x + 0.9 * stick.r, stick.y));
    phone.touch(2, TouchPhase::Down, (attack.x, attack.y));
    phone.app.step_one_tick();
    let view = phone.app.touch_view();
    assert!(view.in_match && view.runs && view.has_pause && !view.has_back);
    assert_eq!(view.keys_down, [true, false, false]);
    assert!(!view.explains_sliding);
    phone.app.let_go_of_everything();
    for _ in 0..2 {
        let view = phone.app.touch_view();
        assert!(!view.runs && view.knob == (0.0, 0.0));
        assert_eq!(view.keys_down, [false; 3]);
        assert!(!phone.is_down(CtrlAction::Attack));
        phone.app.step_one_tick();
    }
    // What the host does for the finger is no reason to hide the keys.
    phone.app.tap_key(VirtualKey::F1);
    ticks_until(&mut phone.app, |app| app.world.battle_paused);
    assert!(phone.app.shows_touch_keys());
}

/// What is not there is not drawn, and a finger finds nothing in its place.
#[test]
fn there_is_only_a_button_for_what_can_be_done() {
    let mut phone = Phone::new(app());
    let there = |phone: &mut Phone| {
        let json = phone.json();
        ["menu", "pause", "back"].map(|name| json[name].is_array())
    };
    assert_eq!(there(&mut phone), [true, false, false], "the title");
    phone.tap(middle(phone.layout.back));
    assert_eq!(phone.app.router.scene, SceneId::Title);
    phone.app.router.title.about_open = true;
    assert_eq!(there(&mut phone), [true, false, true], "a text before it");
    phone.tap(middle(phone.layout.back));
    assert!(!phone.app.router.title.about_open);
    assert_eq!(phone.app.router.scene, SceneId::Title);
    tap(&mut phone.app, 0, PAD_START);
    assert_eq!(phone.app.router.scene, SceneId::ModeSelect);
    assert_eq!(there(&mut phone), [true, false, true], "a menu");
    let back = middle(phone.layout.back);
    phone.touch(1, TouchPhase::Down, back);
    tap(&mut phone.app, 0, PAD_BACK);
    assert_eq!(phone.app.router.scene, SceneId::Title);
    phone.touch(1, TouchPhase::Up, back);
    phone.app.step_one_tick();
    assert_eq!(phone.app.router.scene, SceneId::Title);
    phone.app.quick_vs(FIREN, FREEZE, 0);
    assert_eq!(there(&mut phone), [true, true, false], "a match");
}

#[test]
fn the_ring_of_the_stick_makes_the_fighter_run() {
    for (reach, runs) in [(0.95, true), (0.65, false)] {
        let mut phone = Phone::new(fight());
        let stick = phone.layout.stick;
        phone.touch(1, TouchPhase::Down, (stick.x, stick.y));
        phone.app.step_one_tick();
        phone.touch(1, TouchPhase::Move, (stick.x + reach * stick.r, stick.y));
        let mut has_run = false;
        for _ in 0..20 {
            phone.app.step_one_tick();
            has_run |= frame(&phone.app, 0) == RUNNING;
        }
        assert_eq!(has_run, runs, "{reach}");
    }
}

#[test]
fn the_keys_go_away_when_something_else_is_used() {
    let mut phone = Phone::new(fight());
    assert!(!phone.app.shows_touch_keys());
    let pause = middle(phone.layout.pause);
    phone.tap(pause);
    ticks_until(&mut phone.app, |app| app.world.battle_paused);
    assert!(
        phone.app.shows_touch_keys(),
        "the key of the screen is not one of a keyboard"
    );
    assert_eq!(phone.json()["shown"], true);
    phone.tap(pause);
    ticks_until(&mut phone.app, |app| !app.world.battle_paused);

    // A stick never rests exactly in the middle, which says nothing.
    phone.app.pad_stick(0, 0.05, 0.02);
    phone.app.pad_button(0, WEST, false);
    assert!(phone.app.shows_touch_keys());
    phone.app.pad_stick(0, 0.5, 0.0);
    assert!(!phone.app.shows_touch_keys());
    phone.tap((400.0, 200.0));
    assert!(phone.app.shows_touch_keys());
    phone.app.send_vk_down(b'W');
    assert!(!phone.app.shows_touch_keys());
}
