//! The control settings and the recording profile, used the way players use them: hosts report the
//! mouse and the keys to the engine, and the ticks of the engine do the rest. Calling the functions
//! of the scene directly would not notice that nobody calls them in the game.

use lf2_app::scenes::options::{
    device_box, key_box, name_box, OptionsSubstate, BACK_BUTTON, CANCEL_BUTTON, DEFAULTS_BUTTON,
    FULLSCREEN_BUTTON, KEY_ROWS, RECORD_BUTTON, SAVE_BUTTON,
};
use lf2_app::scenes::title::TitleScene;
use lf2_app::{HostCallbackEvent, Lf2App, SceneId};
use lf2_core::{ControlConfig, CtrlAction, Edition, VirtualKey};
use lf2_render::{encode_bmp_24bpp_dims, Rect};
use lf2_testkit::synthetic::synthetic_vfs;

const EDITIONS: [Edition; 5] = [
    Edition::Vanilla,
    Edition::Kate1,
    Edition::Kate2,
    Edition::Kate3,
    Edition::Ntsd,
];
const CONTROLS_ROW: i32 = 2;
const PROFILE_ROW: i32 = 3;
const NAVY: u32 = 0x12_2565;

fn app(edition: Edition, is_web: bool) -> Lf2App {
    let mut app = Lf2App::new(edition, is_web);
    app.vfs = synthetic_vfs();
    // Narrower and lower than the screen like the real one, green on the left and black elsewhere.
    let wallpaper: Vec<u8> = (0..60 * 40)
        .flat_map(|i| [0, if i % 60 < 30 { 200 } else { 0 }, 0, 255])
        .collect();
    let wallpaper = encode_bmp_24bpp_dims(60, 40, &wallpaper).unwrap();
    app.vfs.write_file("data/ui/MENU_BACK1.bmp", wallpaper);
    assert!(app.load_edition_internal(edition, false) > 0);
    app
}

fn click_at(app: &mut Lf2App, x: i32, y: i32) {
    app.set_mouse(x, y, 1);
    app.step_one_tick();
    app.set_mouse(x, y, 0);
    app.step_one_tick();
}

fn click(app: &mut Lf2App, area: Rect) {
    click_at(app, area.x + area.w / 2, area.y + area.h / 2);
}

fn press(app: &mut Lf2App, vk: u8) {
    app.send_vk_down(vk);
    app.send_vk_up(vk);
    app.step_one_tick();
}

/// Clicks a row of the title screen.
fn open(app: &mut Lf2App, row: i32) {
    assert_eq!(app.router.scene, SceneId::Title);
    let layout = TitleScene::layout(app.edition);
    click_at(app, 400, layout.hit_base_y + row * layout.hit_step_y + 5);
    assert_eq!(app.router.scene, SceneId::Options);
}

fn controls() -> Lf2App {
    let mut app = app(Edition::Vanilla, true);
    open(&mut app, CONTROLS_ROW);
    app
}

fn live_key(app: &Lf2App, player: usize, action: CtrlAction) -> i32 {
    app.router.control_cfg.action_key(player, action)
}

#[test]
fn a_key_is_changed_and_saved_with_the_mouse() {
    for edition in EDITIONS {
        for is_web in [true, false] {
            let mut app = app(edition, is_web);
            open(&mut app, CONTROLS_ROW);
            let before = live_key(&app, 1, CtrlAction::Attack);
            click(&mut app, key_box(1, 4));
            press(&mut app, b'U');
            assert_eq!(live_key(&app, 1, CtrlAction::Attack), before, "not saved");
            click(&mut app, SAVE_BUTTON);

            assert_eq!(app.router.scene, SceneId::Title);
            assert_eq!(live_key(&app, 1, CtrlAction::Attack), i32::from(b'U'));
            let file = app.vfs.read_file("data/control.txt").expect("written");
            let file = ControlConfig::parse(&String::from_utf8_lossy(file)).unwrap();
            assert_eq!(file, app.router.control_cfg);

            // The new key works right away and is there when the page is opened again.
            open(&mut app, CONTROLS_ROW);
            let shown = &app.router.options.cfg;
            assert_eq!(shown.action_key(1, CtrlAction::Attack), i32::from(b'U'));
            click(&mut app, CANCEL_BUTTON);
            app.router.title.cursor = 0;
            app.set_mouse(0, 0, 0);
            press(&mut app, b'U');
            assert_eq!(app.router.scene, SceneId::ModeSelect);
        }
    }
}

#[test]
fn a_box_reacts_exactly_where_it_is_drawn() {
    let mut app = controls();
    let rebinding = |app: &Lf2App| {
        let options = &app.router.options;
        options.rebind_player.zip(options.rebind_action)
    };
    for player in 0..4 {
        for (row, &action) in KEY_ROWS.iter().enumerate() {
            let Rect { x, y, w, h } = key_box(player, row);
            for (dx, dy, inside) in [
                (0, 0, true),
                (w - 1, h - 1, true),
                (-1, 0, false),
                (0, -1, false),
                (w, 0, false),
                (0, h, false),
            ] {
                app.router.options.reset_edit_state();
                click_at(&mut app, x + dx, y + dy);
                let expected = inside.then_some((player, action));
                assert_eq!(rebinding(&app), expected, "{player} {action:?} {dx} {dy}");
            }
        }
    }
    // A short tap that starts and ends between two ticks counts as well.
    app.router.options.reset_edit_state();
    let area = key_box(2, 0);
    app.set_mouse(area.x + 1, area.y + 1, 1);
    app.set_mouse(area.x + 1, area.y + 1, 0);
    app.step_one_tick();
    assert_eq!(rebinding(&app), Some((2, CtrlAction::Up)));
}

/// Keyboards repeat a key that is held down.
#[test]
fn holding_the_new_key_does_not_leave_the_page() {
    let mut app = controls();
    let guard = live_key(&app, 0, CtrlAction::Defend) as u8;
    for key in [guard, VirtualKey::Escape.as_u8()] {
        click(&mut app, key_box(0, 4));
        for _ in 0..5 {
            app.send_vk_down(key);
            app.step_one_tick();
        }
        app.send_vk_up(key);
        app.step_one_tick();
        assert_eq!(app.router.scene, SceneId::Options);
        assert!(!app.router.options.is_rebinding());
    }
    let options = &app.router.options;
    assert_eq!(
        options.cfg.action_key(0, CtrlAction::Attack),
        i32::from(guard)
    );

    // Pressed once more, the key leaves without saving.
    press(&mut app, guard);
    assert_eq!(app.router.scene, SceneId::Title);
    assert_ne!(live_key(&app, 0, CtrlAction::Attack), i32::from(guard));
}

#[test]
fn names_are_typed_in_both_cases() {
    let mut app = controls();
    click(&mut app, name_box(3));
    press(&mut app, VirtualKey::Backspace.as_u8());
    app.send_vk_down(VirtualKey::Shift.as_u8());
    press(&mut app, b'L');
    app.send_vk_up(VirtualKey::Shift.as_u8());
    app.step_one_tick();
    for key in [b'I', b'N', b' ', b'2', VirtualKey::Return.as_u8()] {
        press(&mut app, key);
    }
    assert!(!app.router.options.is_editing_name());
    click(&mut app, SAVE_BUTTON);
    assert_eq!(app.router.control_cfg.players[3].name, "Lin 2");
}

#[test]
fn every_button_works() {
    let mut app = controls();
    app.drain_host_events();
    let before = app.router.control_cfg.clone();

    click(&mut app, key_box(1, 5));
    click(&mut app, device_box(1));
    assert!(!app.router.options.is_rebinding());
    assert_eq!(app.router.options.cfg.players[1].device, 1);
    click(&mut app, RECORD_BUTTON);
    assert!(app.router.options.is_auto_record_enabled());
    click(&mut app, FULLSCREEN_BUTTON);
    let events = app.drain_host_events();
    let toggles = events
        .iter()
        .filter(|event| matches!(event, HostCallbackEvent::ToggleFullscreen));
    assert_eq!(toggles.count(), 1);

    app.router.options.cfg.profile_name = "Somebody".into();
    click(&mut app, DEFAULTS_BUTTON);
    let options = &app.router.options.cfg;
    assert_eq!(options.players, ControlConfig::authentic_defaults().players);
    assert_eq!(options.profile_name, "Somebody", "not on this page");

    click(&mut app, CANCEL_BUTTON);
    assert_eq!(app.router.scene, SceneId::Title);
    assert_eq!(app.router.control_cfg, before);
    open(&mut app, CONTROLS_ROW);
    assert_eq!(app.router.options.cfg.players, before.players);
}

#[test]
fn the_recording_profile_is_left_with_its_button() {
    for edition in EDITIONS {
        let mut app = app(edition, true);
        open(&mut app, PROFILE_ROW);
        let options = &app.router.options;
        assert_eq!(options.substate, OptionsSubstate::ProfileSettings);
        click(&mut app, SAVE_BUTTON);
        assert_eq!(app.router.scene, SceneId::Options, "not on this page");
        click(&mut app, BACK_BUTTON);
        assert_eq!(app.router.scene, SceneId::Title);
    }
}

#[test]
fn nothing_of_the_previous_picture_is_left() {
    for edition in EDITIONS {
        for row in [CONTROLS_ROW, PROFILE_ROW] {
            let mut app = app(edition, true);
            open(&mut app, row);
            app.sw.as_rgba_bytes_mut().fill(255);
            app.render();
            let color = |x, y| app.sw.sample_rgb24(x, y);
            assert_eq!(color(5, 5), 0x00_C800, "the wallpaper");
            assert_eq!(color(35, 5), NAVY, "its black part is transparent");
            assert_eq!(color(5, 60), NAVY, "below the wallpaper");
            assert_eq!(color(790, 545), NAVY, "right of the wallpaper");
        }
    }
}
