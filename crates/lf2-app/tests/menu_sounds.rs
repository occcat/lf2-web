//! Which of the five sounds of the menus is played where, and where none is.
//!
//! Parity: the callers of `0x00401A30`, listed in `docs/original-parity.md`. The character selection
//! and the stages have tests of their own.

use lf2_app::scenes::battle_setup::{
    layout, ROW_DEFENSE, ROW_FIGHT, ROW_FORMATION, ROW_RATIO, ROW_TEAM,
};
use lf2_app::scenes::options::{key_box, name_box, DEFAULTS_BUTTON};
use lf2_app::{CharSelectPhase, Lf2App, OptionsSubstate, SceneId};
use lf2_audio::{ui_sound_id, AudioCommand, PcmSample, UI_SOUND_PATHS};
use lf2_core::{Edition, GameMode, ReplayFrame10, UiSoundId, VirtualKey};
use lf2_gameplay::{TournamentState, WorldEvent, FKEY_SECRET_HEROFIGHTER, FKEY_SECRET_LF2NET};
use lf2_render::Rect;
use lf2_testkit::synthetic::synthetic_vfs;
use UiSoundId::{Cancel, End, Join, Ok, Pass};
use VirtualKey::{Down, Escape, Return, Right, Tab, Up};

/// An app at the title screen that has the sounds of the menus recorded.
fn title() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, false);
    app.vfs = synthetic_vfs();
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    for (id, _) in UI_SOUND_PATHS {
        let sample = PcmSample::new(44_100, 2, vec![1; 2_000]);
        app.audio.insert_sample(ui_sound_id(id), sample);
    }
    app.audio.begin_stream();
    app
}

fn at(scene: SceneId) -> Lf2App {
    let mut app = title();
    app.router.change_scene(scene, None);
    app
}

/// The sounds of the menus since the last call.
fn heard(app: &mut Lf2App) -> Vec<UiSoundId> {
    let commands = app.audio.take_stream_commands(false).into_iter();
    let sounds = commands.filter_map(|command| match command {
        AudioCommand::Play(start) => Some(start.sound_id),
        _ => None,
    });
    let of = |sound| {
        UI_SOUND_PATHS
            .iter()
            .find(|&&(id, _)| ui_sound_id(id) == sound)
    };
    sounds.filter_map(of).map(|(id, _)| *id).collect()
}

/// Presses a key for one tick and returns what is heard.
fn press(app: &mut Lf2App, vk: u8) -> Vec<UiSoundId> {
    app.send_vk_down(vk);
    app.send_vk_up(vk);
    app.step_one_tick();
    app.step_one_tick();
    heard(app)
}

fn press_vk(app: &mut Lf2App, vk: VirtualKey) -> Vec<UiSoundId> {
    press(app, vk.as_u8())
}

/// Clicks the middle of an area and returns what is heard.
fn click(app: &mut Lf2App, area: Rect) -> Vec<UiSoundId> {
    let (x, y) = (area.x + area.w / 2, area.y + area.h / 2);
    for buttons in [0, 1, 0] {
        app.set_mouse(x, y, buttons);
        app.step_one_tick();
    }
    heard(app)
}

#[test]
fn the_cursor_moves_in_silence() {
    for scene in [SceneId::Title, SceneId::ModeSelect, SceneId::NetLobby] {
        let mut app = at(scene);
        assert_eq!(press_vk(&mut app, Down), [], "{scene:?}");
        assert_eq!(press_vk(&mut app, Up), [], "{scene:?}");
        assert_eq!(app.router.scene, scene);
    }

    let mut app = at(SceneId::ReplayBrowser);
    app.router.replay_browser.files = vec!["b.lfr".into(), "a.lfr".into()];
    assert_eq!(press_vk(&mut app, Down), []);
    assert_eq!(app.router.replay_browser.cursor, 1);
    assert_eq!(press_vk(&mut app, Up), []);
    assert_eq!(app.router.replay_browser.cursor, 0);
}

/// `0x00431D10`: "Quit" is the last row.
#[test]
fn every_mode_but_quit_is_answered() {
    let mut app = at(SceneId::ModeSelect);
    assert_eq!(press_vk(&mut app, Return), [Ok]);
    assert_eq!(app.router.scene, SceneId::CharSelect);

    let mut app = at(SceneId::ModeSelect);
    press_vk(&mut app, Up);
    assert_eq!(press_vk(&mut app, Return), []);
    assert_eq!(app.router.scene, SceneId::Title);
}

/// `0x004246B0`: names and keys are changed without a sound.
#[test]
fn only_leaving_the_controls_is_answered() {
    let mut app = title();
    app.router.options.substate = OptionsSubstate::ControlSettings;
    app.router.change_scene(SceneId::Options, None);
    assert_eq!(click(&mut app, name_box(0)), []);
    assert!(app.router.options.is_editing_name());
    assert_eq!(press_vk(&mut app, Return), []);
    for vk in [b'P', Escape.as_u8()] {
        assert_eq!(click(&mut app, key_box(0, 0)), []);
        assert!(app.router.options.is_rebinding());
        assert_eq!(press(&mut app, vk), []);
    }
    assert_eq!(click(&mut app, DEFAULTS_BUTTON), []);
    assert_eq!(app.router.scene, SceneId::Options);
    assert_eq!(press_vk(&mut app, Escape), [Cancel]);
    assert_eq!(app.router.scene, SceneId::Title);
}

/// `0x00438B40`: what changes an army sounds like joining.
#[test]
fn only_changes_of_the_armies_are_answered() {
    let mut app = at(SceneId::BattleSetup);
    app.router.char_select.selected_mode = GameMode::Battle;
    app.router.battle_setup.cursor = ROW_TEAM;
    for vk in [Right, Down, Up] {
        assert_eq!(press_vk(&mut app, vk), [], "{vk:?}");
    }
    for row in [ROW_FORMATION, ROW_RATIO, ROW_DEFENSE] {
        app.router.battle_setup.cursor = row;
        assert_eq!(press_vk(&mut app, Right), [Join]);
    }

    assert_eq!(click(&mut app, layout::team(1)), []);
    assert_eq!(click(&mut app, layout::defense(1)), [Join]);
    assert_eq!(click(&mut app, layout::default_setting(1)), []);
    assert!(app.router.battle_setup.panel_open());
    for line in 0..layout::PANEL_LINES {
        let line = layout::panel_line(1, line);
        assert_eq!(click(&mut app, line), [Join], "{line:?}");
    }

    app.router.battle_setup.cursor = ROW_FIGHT;
    assert_eq!(press_vk(&mut app, Return), [Join]);
    assert_eq!(app.router.char_select.phase, CharSelectPhase::MatchOptions);
}

/// `0x00432AB0`: choosing the contestants and leaving the champions are silent.
#[test]
fn a_championship_begins_and_ends_with_a_sound_only() {
    let mut app = at(SceneId::ModeSelect);
    app.router.mode_select.cursor = 2;
    assert_eq!(press_vk(&mut app, Return), [Ok]);
    assert_eq!(app.router.scene, SceneId::Tournament);
    for vk in [Down, Up, Right, Tab, Tab, Up] {
        assert_eq!(press_vk(&mut app, vk), [], "{vk:?}");
    }
    assert_eq!(press_vk(&mut app, Return), [Ok]);
    (0..9).for_each(|_| app.step_one_tick());
    assert_eq!(heard(&mut app), [Ok, Ok]);
    assert_eq!(app.world.tournament_mgr.state, TournamentState::Ladder);

    app.world.tournament_mgr.state = TournamentState::Victory;
    (0..50).for_each(|_| app.step_one_tick());
    assert_eq!(heard(&mut app), [Pass]);
    assert_eq!(press_vk(&mut app, Return), []);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
}

/// `0x00416C70`, `0x00416CA0`
#[test]
fn each_password_has_its_sound() {
    for (password, sound) in [(&b"LF2.NET"[..], Pass), (b"HEROFIGHTER.COM", End)] {
        let mut app = at(SceneId::CharSelect);
        let vk = |&c| {
            if c == b'.' {
                VirtualKey::OemPeriod.as_u8()
            } else {
                c
            }
        };
        let (last, first) = password.split_last().unwrap();
        first.iter().for_each(|c| app.send_vk_down(vk(c)));
        heard(&mut app);
        app.send_vk_down(vk(last));
        assert_eq!(heard(&mut app), [sound]);
    }
    // The same out of a recording.
    let mut app = title();
    for (key, sound) in [(FKEY_SECRET_LF2NET, Pass), (FKEY_SECRET_HEROFIGHTER, End)] {
        app.world
            .dispatch_fkey_action(key, &mut ReplayFrame10::default());
        let events = std::mem::take(&mut app.world.world_events);
        assert_eq!(events, [WorldEvent::UiSound(sound)]);
    }
}

/// `0x00416DD0`
#[test]
fn a_pause_makes_no_sound() {
    let mut app = title();
    let f1 = VirtualKey::F1.as_u8();
    for paused in [true, false] {
        app.world
            .dispatch_fkey_action(f1, &mut ReplayFrame10::default());
        app.world.pause_state = i32::from(paused);
        let events = std::mem::take(&mut app.world.world_events);
        assert_eq!(events, [WorldEvent::BgmPause(paused)]);
    }
}

/// The button of the web page. It played two sounds at once, one of them the fanfare.
#[test]
fn the_sound_check_is_one_short_sound() {
    let mut app = title();
    app.test_sound();
    assert_eq!(heard(&mut app), [Ok]);
}
