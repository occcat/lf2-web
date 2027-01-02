//! The control settings and the recording profile, used the way players use them: hosts report the
//! mouse and the keys to the engine, and the ticks of the engine do the rest. Calling the functions
//! of the scene directly would not notice that nobody calls them in the game.

use lf2_app::scenes::options::{
    device_box, key_box, name_box, OptionsSubstate, BACK_BUTTON, CANCEL_BUTTON, DEFAULTS_BUTTON,
    FULLSCREEN_BUTTON, INTERPOLATION_BOX, KEY_ROWS, SAVE_BUTTON,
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
    let controls = ControlConfig::authentic_defaults().to_control_txt();
    app.vfs
        .write_file("data/control.txt", controls.into_bytes());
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
    let layout = TitleScene::layout(app.edition());
    click_at(app, 400, layout.hit_base_y + row * layout.hit_step_y + 5);
    assert_eq!(app.router.scene, SceneId::Options);
}

fn controls() -> Lf2App {
    let mut app = app(Edition::Vanilla, true);
    open(&mut app, CONTROLS_ROW);
    app
}

/// What the host has to keep.
fn saved_controls(app: &mut Lf2App) -> Option<(Edition, String)> {
    app.drain_host_events()
        .into_iter()
        .find_map(|event| match event {
            HostCallbackEvent::ControlsSaved { edition, text } => Some((edition, text)),
            _ => None,
        })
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
            let (saved_in, text) = saved_controls(&mut app).expect("the host is told");
            assert_eq!(saved_in, edition);
            let saved = ControlConfig::parse_saved(&text).unwrap();
            assert_eq!(saved, app.router.control_cfg);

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
    // Nothing is plugged in, so that the box goes from the keyboard to the keyboard. It still gives
    // up a key that is waited for.
    for player in 0..4 {
        let Rect { x, y, w, h } = device_box(player);
        for (dx, dy, inside) in [
            (0, 0, true),
            (w - 1, h - 1, true),
            (-1, 0, false),
            (0, -1, false),
            (w, 0, false),
            (0, h, false),
        ] {
            click(&mut app, key_box(player, 0));
            click_at(&mut app, x + dx, y + dy);
            assert_eq!(rebinding(&app).is_none(), inside, "{player} {dx} {dy}");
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
fn smooth_motion_changes_at_once_and_only_where_it_is_offered() {
    let (left, right) = (VirtualKey::Left.as_u8(), VirtualKey::Right.as_u8());
    // The web page has a button for it, and tests without a window do not ask.
    for is_web in [true, false] {
        let mut app = app(Edition::Kate1, is_web);
        open(&mut app, CONTROLS_ROW);
        click(&mut app, INTERPOLATION_BOX);
        press(&mut app, left);
        assert!(!app.subtick_interpolation());
        app.set_subtick_interpolation(true);
        assert_eq!(app.router.options.interpolation, None);
        click(&mut app, INTERPOLATION_BOX);
        press(&mut app, right);
        assert!(app.subtick_interpolation());
    }

    let mut app = app(Edition::Kate1, false);
    app.set_subtick_interpolation(true);
    app.offer_subtick_interpolation();
    open(&mut app, CONTROLS_ROW);
    let is_on = |app: &Lf2App| {
        let on = app.subtick_interpolation();
        assert_eq!(app.router.options.interpolation, Some(on));
        assert_eq!(app.router.scene, SceneId::Options);
        on
    };
    assert!(is_on(&app));
    click(&mut app, INTERPOLATION_BOX);
    assert!(!is_on(&app));
    for key in [left, right] {
        let before = is_on(&app);
        for _ in 0..5 {
            app.send_vk_down(key); // Held down, which is one press.
            app.step_one_tick();
        }
        app.send_vk_up(key);
        app.step_one_tick();
        assert_ne!(is_on(&app), before);
    }
    let Rect { x, y, w, h } = INTERPOLATION_BOX;
    for (x, y) in [(x - 1, y), (x, y - 1), (x + w, y), (x, y + h)] {
        click_at(&mut app, x, y);
        assert!(!is_on(&app), "{x} {y}");
    }

    // As a new key for a fighter it is nothing else.
    click(&mut app, key_box(0, 4));
    press(&mut app, left);
    assert!(!is_on(&app) && !app.router.options.is_rebinding());

    // It does not wait for "SAVE", and the other page has no line for it.
    press(&mut app, right);
    click(&mut app, CANCEL_BUTTON);
    assert!(app.subtick_interpolation());
    open(&mut app, PROFILE_ROW);
    click(&mut app, INTERPOLATION_BOX);
    press(&mut app, right);
    assert!(is_on(&app));

    // The next match is drawn that way.
    app.quick_vs(11, 10, 5);
    assert!(app.is_interpolating());
}

#[test]
fn saved_controls_come_back_in_the_next_run() {
    for edition in EDITIONS {
        let mut first = app(edition, true);
        open(&mut first, CONTROLS_ROW);
        click(&mut first, key_box(3, 6));
        press(&mut first, b'Q');
        click(&mut first, name_box(3));
        press(&mut first, b'X');
        press(&mut first, VirtualKey::Return.as_u8());
        click(&mut first, SAVE_BUTTON);
        let (_, text) = saved_controls(&mut first).unwrap();

        let mut next = app(edition, true);
        assert_ne!(live_key(&next, 3, CtrlAction::Defend), i32::from(b'Q'));
        assert!(next.restore_controls(&text));
        assert_eq!(next.router.p1_preset, 2);
        assert_eq!(next.router.control_cfg, first.router.control_cfg);
        assert_eq!(next.router.title.notice, None);
        assert_eq!(saved_controls(&mut next), None, "the host has it already");

        // Loading the files of the game again, or another edition with its own keys, changes nothing.
        let other = if edition == Edition::Ntsd { 0 } else { 4 };
        next.reload_edition_assets();
        assert_eq!(live_key(&next, 3, CtrlAction::Defend), i32::from(b'Q'));
        next.set_edition_index(other);
        next.reload_edition_assets();
        assert_ne!(live_key(&next, 3, CtrlAction::Defend), i32::from(b'Q'));
        next.set_edition_index(edition.as_index());
        next.reload_edition_assets();
        assert_eq!(next.router.control_cfg, first.router.control_cfg);

        // The other presets only have keys. The names are still the player's.
        next.apply_p1_preset(0);
        next.reload_edition_assets();
        assert_eq!(live_key(&next, 3, CtrlAction::Defend), i32::from(b'U'));
        assert_eq!(next.router.control_cfg.players[3].name, "4x");
    }
}

#[test]
fn trouble_with_the_saved_controls_is_told_until_the_title_is_left() {
    let brightest = |app: &mut Lf2App| {
        app.render();
        let line = (100..700).map(|x| app.sw.sample_rgb24(x, 535) >> 16);
        line.max().unwrap()
    };
    for edition in EDITIONS {
        for damaged in [true, false] {
            let mut app = app(edition, true);
            let before = (app.router.control_cfg.clone(), app.router.p1_preset);
            let without = brightest(&mut app);
            if damaged {
                assert!(!app.restore_controls("0 104 98"));
            } else {
                app.controls_not_kept();
            }
            assert_eq!(
                (app.router.control_cfg.clone(), app.router.p1_preset),
                before
            );
            assert!(app.router.title.notice.is_some());
            assert!(app.needs_render());
            assert!(brightest(&mut app) > without);

            open(&mut app, CONTROLS_ROW);
            click(&mut app, CANCEL_BUTTON);
            assert_eq!(app.router.title.notice, None);
            assert_eq!(brightest(&mut app), without);
        }
    }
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
