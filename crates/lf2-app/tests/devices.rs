//! Gamepads and the touch screen, used the way hosts report them: the ticks of the engine do the
//! rest. What a whole match looks like with them is in `room_rollback.rs`.

use lf2_app::devices::{Device, PAD_BACK, PAD_START};
use lf2_app::scenes::options::{device_box, key_box, SAVE_BUTTON};
use lf2_app::scenes::title::TitleScene;
use lf2_app::{HostCallbackEvent, Lf2App, OptionsSubstate, SceneId};
use lf2_core::{CtrlAction, Edition, VirtualKey};
use lf2_render::Rect;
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
    let keys = |app: &Lf2App| {
        let state: serde_json::Value = serde_json::from_str(&app.build_state_json()).unwrap();
        state["playerKeys"][0][4].as_i64().unwrap()
    };
    let before = keys(&app);
    app.connect_pad(0);
    assert_eq!(keys(&app), before, "the keyboard still works");
    let mut cfg = app.router.control_cfg.clone();
    Device::Pad(0).give_to(&mut cfg.players[0]);
    assert!(app.restore_controls(&cfg.to_control_txt()));
    assert_eq!(keys(&app), 1000 + i64::from(WEST));
    app.disconnect_pad(0);
    assert_eq!(keys(&app), before);
}
