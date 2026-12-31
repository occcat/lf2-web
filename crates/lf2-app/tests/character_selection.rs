//! The character selection as people use it: every test presses keys, from the title screen on.
//!
//! Parity: `0x00429730`.

use lf2_app::{CharSelectPhase, Lf2App, MatchOption, SceneId, SeatStep, VISIBLE_MODES};
use lf2_audio::{ui_sound_id, AudioCommand, PcmSample, UI_SOUND_PATHS};
use lf2_core::{CtrlAction, Edition, GameMode, UiSoundId, VirtualKey};
use lf2_data::encrypt_dat;
use lf2_render::RenderCommand;
use lf2_testkit::synthetic::synthetic_vfs;
use CtrlAction::{Attack, Down, Jump, Left, Right, Up};

const PUNCH: u32 = 60;

/// Goes from the title screen to the character selection of `mode`.
fn choose_mode(mode: GameMode) -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    app.vfs.write_file(
        "data/stage.dat",
        encrypt_dat(b"<stage> id: 0\n<phase> bound: 2400\n  id: 5 hp: 500 x: 2300\n<phase_end>\n<stage_end>\n"),
    );
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    press_vk(&mut app, VirtualKey::Return);
    let row = VISIBLE_MODES.iter().position(|&m| m == mode).unwrap();
    press(&mut app, 0, &vec![Down; row]);
    press(&mut app, 0, &[Attack]);
    assert_eq!(app.router.scene, SceneId::CharSelect);
    app
}

/// Presses and releases a key, then runs the tick that sees it.
fn press_vk(app: &mut Lf2App, vk: VirtualKey) {
    app.send_vk_down(vk.as_u8());
    app.send_vk_up(vk.as_u8());
    app.step_one_tick();
}

/// Presses keys of the player in `seat`, one per tick.
fn press(app: &mut Lf2App, seat: usize, actions: &[CtrlAction]) {
    for &action in actions {
        let vk = app.router.control_cfg.players[seat].keys[action as usize] as u8;
        app.send_vk_down(vk);
        app.send_vk_up(vk);
        app.step_one_tick();
    }
}

fn phase(app: &Lf2App) -> CharSelectPhase {
    app.router.char_select.phase
}

/// What the seats are doing, one letter for each.
fn seats(app: &Lf2App) -> String {
    (0..8)
        .map(|seat| match app.router.char_select.seat_step(seat) {
            SeatStep::Empty => '-',
            SeatStep::Waiting => 'w',
            SeatStep::Fighter => 'f',
            SeatStep::Team => 't',
            SeatStep::Ready => 'r',
        })
        .collect()
}

fn team(app: &Lf2App, seat: usize) -> i32 {
    app.router.char_select.slots[seat].team
}

fn fighter(app: &Lf2App, seat: usize) -> usize {
    app.router.char_select.slots[seat].roster_idx
}

/// Lets the countdown run out and returns how many ticks that took.
fn wait_for_computers(app: &mut Lf2App) -> usize {
    let mut ticks = 0;
    while phase(app) == CharSelectPhase::Players {
        app.step_one_tick();
        ticks += 1;
        assert!(ticks <= 150);
    }
    ticks
}

/// A versus match of these humans, each in a team, up to the question for the computers.
fn versus(humans: &[(usize, i32)]) -> Lf2App {
    let mut app = choose_mode(GameMode::Vs);
    for &(seat, team) in humans {
        press(&mut app, seat, &[Attack, Attack]);
        press(&mut app, seat, &vec![Right; team as usize]);
        press(&mut app, seat, &[Attack]);
    }
    wait_for_computers(&mut app);
    assert_eq!(phase(&app), CharSelectPhase::CpuCount);
    app
}

fn choose_option(app: &mut Lf2App, option: MatchOption) {
    assert_eq!(phase(app), CharSelectPhase::MatchOptions);
    while app.router.char_select.option != option {
        press_vk(app, VirtualKey::Down);
    }
}

fn fight(app: &mut Lf2App) {
    choose_option(app, MatchOption::Fight);
    press_vk(app, VirtualKey::Return);
    assert_eq!(app.router.scene, SceneId::Battle);
}

/// Has the sounds of the menus recorded from now on.
fn listen(app: &mut Lf2App) {
    for (id, _) in UI_SOUND_PATHS {
        let sample = PcmSample::new(44_100, 2, vec![1; 2_000]);
        app.audio.insert_sample(ui_sound_id(id), sample);
    }
    app.audio.begin_stream();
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

/// Teams of the fighters in the match.
fn teams(app: &Lf2App) -> Vec<u32> {
    let pool = &app.world.pool;
    let fighters = (0..20).filter(|&slot| pool.exists[slot] && pool.slots[slot].team != 5);
    fighters.map(|slot| pool.slots[slot].team).collect()
}

/// Ticks until the match is over, if that is within three seconds.
fn over_after(app: &mut Lf2App) -> Option<usize> {
    (0..90).find(|_| {
        app.step_one_tick();
        app.world.round_counter > 0
    })
}

/// Puts the second fighter in front of the first, who punches once.
fn first_hurts_second(app: &mut Lf2App) -> bool {
    for (slot, x) in [(0, 550), (1, 600)] {
        let fighter = &mut app.world.pool.slots[slot];
        fighter.blink_time = 0;
        fighter.facing = 0;
        fighter.x = x;
        fighter.x_position = f64::from(x);
        fighter.z = 400;
        fighter.z_position = 400.0;
    }
    app.world.pool.slots[0].frame_id1 = PUNCH;
    let before = app.world.pool.slots[1].hp;
    for _ in 0..30 {
        app.step_one_tick();
    }
    app.world.pool.slots[1].hp < before
}

#[test]
fn players_choose_a_fighter_then_a_team_and_can_go_back() {
    let mut app = choose_mode(GameMode::Vs);
    assert_eq!(seats(&app), "--------");
    press(&mut app, 0, &[Attack]);
    assert_eq!(seats(&app), "f-------");

    // Everybody starts with "Random". Up returns to it.
    assert_eq!(fighter(&app, 0), 0);
    press(&mut app, 0, &[Right, Right]);
    assert_eq!(fighter(&app, 0), 2);
    press(&mut app, 0, &[Left]);
    assert_eq!(fighter(&app, 0), 1);
    press(&mut app, 0, &[Up]);
    assert_eq!(fighter(&app, 0), 0);
    press(&mut app, 0, &[Right, Attack]);
    assert_eq!(seats(&app), "t-------");

    // "Independent" comes first, and the teams go around in both directions.
    assert_eq!(team(&app, 0), 0);
    let mut seen = vec![];
    for _ in 0..5 {
        press(&mut app, 0, &[Right]);
        seen.push(team(&app, 0));
    }
    assert_eq!(seen, [1, 2, 3, 4, 0]);
    press(&mut app, 0, &[Left]);
    assert_eq!(team(&app, 0), 4);
    // Up and down are not for teams.
    press(&mut app, 0, &[Up, Down]);
    assert_eq!((team(&app, 0), fighter(&app, 0)), (4, 1));

    // Jump goes back one step at a time, from the seat to the menu.
    press(&mut app, 0, &[Jump]);
    assert_eq!(seats(&app), "f-------");
    press(&mut app, 0, &[Jump]);
    assert_eq!(seats(&app), "--------");
    press(&mut app, 1, &[Jump]);
    assert_eq!(app.router.scene, SceneId::ModeSelect);

    // The next match begins with the same teams, but fighters are chosen anew.
    press(&mut app, 0, &[Attack, Attack]);
    assert_eq!(seats(&app), "f-------");
    assert_eq!((team(&app, 0), fighter(&app, 0)), (4, 0));
}

#[test]
fn others_can_join_until_the_countdown_is_over() {
    let ready = [Attack, Attack, Attack];
    let mut app = choose_mode(GameMode::Vs);
    press(&mut app, 0, &ready);
    assert_eq!(seats(&app), "r-------");
    // The tick of the last press already counts.
    assert_eq!(wait_for_computers(&mut app), 149);

    // It waits for everybody who is choosing, and starts over.
    let mut app = choose_mode(GameMode::Vs);
    press(&mut app, 0, &ready);
    for _ in 0..100 {
        app.step_one_tick();
    }
    assert_eq!(app.router.char_select.seconds_left(), Some(2));
    press(&mut app, 1, &[Attack]);
    assert_eq!(app.router.char_select.seconds_left(), None);
    // Nobody is counting, so jump takes the ready player back.
    press(&mut app, 0, &[Jump]);
    assert_eq!(seats(&app), "tf------");
    press(&mut app, 0, &[Attack]);
    press(&mut app, 1, &[Attack, Attack]);
    assert_eq!(app.router.char_select.seconds_left(), Some(5));

    // Jump shortens it by a second. Together with the time that passes, five are enough.
    press(&mut app, 0, &[Jump]);
    press(&mut app, 1, &[Jump, Jump, Jump]);
    assert_eq!(phase(&app), CharSelectPhase::Players);
    press(&mut app, 0, &[Jump]);
    assert_eq!(phase(&app), CharSelectPhase::CpuCount);
}

#[test]
fn a_match_needs_two_sides() {
    let range = |humans: &[(usize, i32)]| versus(humans).router.char_select.cpu_range();
    assert_eq!(range(&[(0, 1)]), (1, 7));
    assert_eq!(range(&[(0, 0)]), (1, 7));
    assert_eq!(range(&[(0, 3), (2, 3)]), (1, 6));
    assert_eq!(range(&[(0, 1), (1, 2)]), (0, 6));
    // Two "Independent" players are against each other.
    assert_eq!(range(&[(0, 0), (1, 0)]), (0, 6));

    // The number goes around between the two.
    let mut app = versus(&[(0, 1)]);
    assert_eq!(app.router.char_select.cpu_count, 1);
    press(&mut app, 0, &[Left]);
    assert_eq!(app.router.char_select.cpu_count, 7);
    press(&mut app, 0, &[Right]);
    assert_eq!(app.router.char_select.cpu_count, 1);
}

#[test]
fn players_choose_for_each_computer() {
    let mut app = versus(&[(0, 1), (2, 1)]);
    press(&mut app, 0, &[Right, Right, Attack]);
    assert_eq!(phase(&app), CharSelectPhase::Computers);
    // They take the first empty seats, one after the other.
    assert_eq!(seats(&app), "rfrww---");
    press(&mut app, 0, &[Right, Right, Attack]);
    assert_eq!(seats(&app), "rtrww---");
    // Any of the players may choose.
    press(&mut app, 2, &[Right, Right, Attack]);
    assert_eq!(seats(&app), "rrrfw---");
    assert_eq!((fighter(&app, 1), team(&app, 1)), (2, 2));

    // Jump goes back through the same steps.
    press(&mut app, 0, &[Attack, Jump]);
    assert_eq!(seats(&app), "rrrfw---");
    press(&mut app, 0, &[Jump]);
    assert_eq!(seats(&app), "rtrww---");
    press(&mut app, 0, &[Jump]);
    assert_eq!(seats(&app), "rfrww---");
    press(&mut app, 0, &[Jump]);
    assert_eq!(phase(&app), CharSelectPhase::CpuCount);
    assert_eq!(seats(&app), "r-r-----");
    assert_eq!(app.router.char_select.cpu_count, 3);

    press(&mut app, 0, &[Attack]);
    // What was chosen before is still there.
    assert_eq!((fighter(&app, 1), team(&app, 1)), (2, 2));
    press(&mut app, 0, &[Attack, Attack]);
    press(&mut app, 0, &[Attack, Right, Attack]);
    press(&mut app, 0, &[Attack, Attack]);
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
    fight(&mut app);
    // "Independent" is 10 + the object slot.
    assert_eq!(teams(&app), [1, 1, 2, 1, 24]);
    assert_eq!(over_after(&mut app), None);
}

/// The last computer cannot join everybody else, or nobody would be left to fight against.
#[test]
fn computers_do_not_end_up_with_everybody_on_one_side() {
    // The player changes to team 2 and adds one computer.
    let mut app = versus(&[(0, 2)]);
    press(&mut app, 0, &[Attack, Attack]);
    let mut seen = vec![];
    for _ in 0..5 {
        press(&mut app, 0, &[Right]);
        seen.push(team(&app, 1));
    }
    assert_eq!(seen, [1, 3, 4, 0, 1]);
    press(&mut app, 0, &[Attack]);
    fight(&mut app);
    assert_eq!(teams(&app), [2, 1]);
    assert_eq!(over_after(&mut app), None);

    // The third player is alone, so the computer sits in front of the human.
    let mut app = versus(&[(2, 1)]);
    press(&mut app, 2, &[Attack, Attack, Right, Attack]);
    fight(&mut app);
    assert_eq!(teams(&app), [1, 2]);
    assert_eq!(over_after(&mut app), None);

    // Only the last one is limited. It moves on from a team that was fine before.
    let mut app = versus(&[(0, 1)]);
    press(&mut app, 0, &[Right, Attack]);
    press(&mut app, 0, &[Attack, Right, Attack]);
    assert_eq!(team(&app, 1), 1);
    press(&mut app, 0, &[Attack, Right, Right, Right, Right]);
    assert_eq!(team(&app, 2), 0);
    press(&mut app, 0, &[Right]);
    assert_eq!(team(&app, 2), 2);
}

#[test]
fn independent_players_fight_each_other() {
    let mut app = versus(&[(0, 0), (1, 0)]);
    press(&mut app, 0, &[Attack]);
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
    fight(&mut app);
    assert_eq!(teams(&app), [10, 11]);
    assert_eq!(over_after(&mut app), None);

    // They hurt each other, and the match is over when one is down.
    assert!(first_hurts_second(&mut app));
    app.world.pool.slots[1].hp = 0;
    assert!(over_after(&mut app).is_some());
}

/// Every mode has its own teams to begin with, and only "VS mode" keeps the ones chosen before.
#[test]
fn every_mode_begins_with_its_own_teams() {
    let teams = |app: &Lf2App| app.router.char_select.slots.map(|slot| slot.team);
    assert_eq!(teams(&choose_mode(GameMode::Vs)), [0; 8]);
    assert_eq!(teams(&choose_mode(GameMode::Stage)), [1; 8]);
    let mut battle = choose_mode(GameMode::Battle);
    assert_eq!(teams(&battle), [1, 1, 1, 1, 2, 2, 2, 2]);

    let select = &mut battle.router.char_select;
    select.enter(GameMode::Vs);
    assert_eq!(select.slots.map(|slot| slot.team), [1, 1, 1, 1, 2, 2, 2, 2]);
    select.enter(GameMode::Stage);
    assert_eq!(select.slots.map(|slot| slot.team), [1; 8]);
}

#[test]
fn players_on_a_stage_do_not_hurt_each_other() {
    for survival in [false, true] {
        let mut app = choose_mode(GameMode::Stage);
        for seat in [0, 1] {
            press(&mut app, seat, &[Attack, Attack]);
        }
        wait_for_computers(&mut app);
        press(&mut app, 0, &[Attack]);
        if survival {
            choose_option(&mut app, MatchOption::Arena);
            press(&mut app, 0, &[Attack; 5]);
        }
        fight(&mut app);
        assert_eq!(app.world.is_survival_stage, survival);
        assert_eq!(teams(&app)[..2], [1, 1]);
        assert!(!first_hurts_second(&mut app));
    }
}

/// On a stage everybody is in team 1, and computers can come along.
#[test]
fn a_stage_does_not_ask_for_teams() {
    let mut app = choose_mode(GameMode::Stage);
    press(&mut app, 1, &[Attack, Attack]);
    assert_eq!(seats(&app), "-r------");
    wait_for_computers(&mut app);
    assert_eq!(app.router.char_select.cpu_range(), (0, 7));
    assert_eq!(app.router.char_select.cpu_count, 0);
    press(&mut app, 1, &[Right, Right, Attack]);
    assert_eq!(seats(&app), "frw-----");
    press(&mut app, 1, &[Attack]);
    assert_eq!(seats(&app), "rrf-----");
    press(&mut app, 1, &[Jump]);
    assert_eq!(seats(&app), "frw-----");
    press(&mut app, 1, &[Attack, Attack]);
    fight(&mut app);
    assert_eq!(app.world.mode, GameMode::Stage);
    assert_eq!(teams(&app), [1, 1, 1]);
}

/// Battle mode has two armies, and no "Independent".
#[test]
fn battle_mode_has_two_teams() {
    let mut app = choose_mode(GameMode::Battle);
    press(&mut app, 0, &[Attack, Attack]);
    let mut seen = vec![team(&app, 0)];
    for _ in 0..3 {
        press(&mut app, 0, &[Right]);
        seen.push(team(&app, 0));
    }
    assert_eq!(seen, [1, 2, 1, 2]);
    press(&mut app, 0, &[Attack]);
    wait_for_computers(&mut app);
    press(&mut app, 0, &[Attack, Attack]);
    // Everyone else is in team 2, so there is only one left.
    press(&mut app, 0, &[Right, Left]);
    assert_eq!(team(&app, 1), 1);
    press(&mut app, 0, &[Attack]);
    assert_eq!(app.router.scene, SceneId::BattleSetup);
}

#[test]
fn random_fighters_are_drawn_before_the_options_and_again_on_demand() {
    let mut app = versus(&[(0, 1)]);
    press(&mut app, 0, &[Attack]);
    // The computer gets a certain fighter, the human any.
    press(&mut app, 0, &[Right, Attack, Right, Attack]);
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
    assert_eq!(app.router.char_select.option, MatchOption::ResetRandom);
    let mut drawn = vec![];
    for _ in 0..12 {
        drawn.push(fighter(&app, 0));
        assert_eq!(fighter(&app, 1), 1);
        press(&mut app, 0, &[Attack]);
    }
    drawn.sort_unstable();
    drawn.dedup();
    assert!(drawn.len() > 1 && !drawn.contains(&0), "{drawn:?}");

    // The match has the fighters that the options showed.
    let shown = fighter(&app, 0);
    fight(&mut app);
    let id = app.roster()[shown].id;
    let file = app.world.pool.slots[0].file_idx;
    assert_eq!(app.db.as_ref().unwrap().file_idx_by_id(id), Some(file));
}

#[test]
fn reset_all_starts_over_and_exit_leaves() {
    let mut app = versus(&[(0, 1)]);
    press(&mut app, 0, &[Attack, Right, Attack, Right, Attack]);
    // Jump does nothing here.
    press(&mut app, 0, &[Jump]);
    choose_option(&mut app, MatchOption::ResetAll);
    press(&mut app, 0, &[Attack]);
    assert_eq!(phase(&app), CharSelectPhase::Players);
    assert_eq!(seats(&app), "--------");
    // Those drawn by lot are "Random" again, the others keep their fighter, and all their team.
    assert_eq!((fighter(&app, 0), fighter(&app, 1)), (0, 1));
    assert_eq!((team(&app, 0), team(&app, 1)), (1, 2));

    press(&mut app, 0, &[Attack, Attack, Attack]);
    wait_for_computers(&mut app);
    press(&mut app, 0, &[Attack, Attack, Attack]);
    choose_option(&mut app, MatchOption::Exit);
    press(&mut app, 0, &[Attack]);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
}

/// After a match the options are open again with the same fighters, so that attack starts the next.
#[test]
fn a_match_returns_to_its_options() {
    let mut app = versus(&[(0, 1)]);
    press(&mut app, 0, &[Attack, Attack, Right, Attack]);
    let chosen = app.router.char_select.slots;
    for _ in 0..2 {
        fight(&mut app);
        let music = app.audio.bgm.wma_path().to_owned();
        assert!(music.starts_with("bgm/"));
        press_vk(&mut app, VirtualKey::F4);
        for _ in 0..5 {
            app.step_one_tick();
        }
        assert_eq!(app.router.scene, SceneId::CharSelect);
        assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
        assert_eq!(app.router.char_select.option, MatchOption::Fight);
        assert_eq!(app.router.char_select.slots, chosen);
        assert_eq!(app.audio.bgm.wma_path(), music);
    }
}

/// Some stages play their music as a sound, which turns off the usual music and ends with the match.
#[test]
fn a_stage_with_its_own_music_leaves_no_silence_behind() {
    const THEME: u32 = 40;
    for enabled in [true, false] {
        let mut app = choose_mode(GameMode::Stage);
        press(&mut app, 0, &[Attack, Attack]);
        wait_for_computers(&mut app);
        press(&mut app, 0, &[Attack]);
        app.audio.bgm.set_enabled(enabled);
        fight(&mut app);
        app.audio.register_sound_path(THEME, "data/m_theme.wav");
        let sample = PcmSample::new(44_100, 2, vec![1; 88_200]);
        app.audio.insert_sample(THEME, sample);
        app.audio.play_sound(THEME, false, 100, 100, 100);
        assert_eq!(app.audio.bgm.wma_path(), "");
        assert!(app.audio.active_kate_bgm_path().is_some());

        press_vk(&mut app, VirtualKey::F4);
        app.step_one_tick();
        assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
        assert_eq!(app.audio.active_kate_bgm_path(), None);
        assert_eq!(app.audio.bgm.is_playing(), enabled);
        let music = if enabled { "bgm/main.wma" } else { "" };
        assert_eq!(app.audio.bgm.wma_path(), music);
    }
}

/// The original keeps the fanfare for whoever wins something. No sound tells that the countdown is
/// over, and every row of the options answers with the same one.
#[test]
fn no_fanfare_on_the_way_into_a_stage() {
    use UiSoundId::{Join, Ok};
    let mut app = choose_mode(GameMode::Stage);
    listen(&mut app);
    press(&mut app, 0, &[Attack, Attack]);
    assert_eq!(heard(&mut app), [Join, Join]);
    wait_for_computers(&mut app);
    assert_eq!(heard(&mut app), []);
    press(&mut app, 0, &[Attack]);
    assert_eq!(heard(&mut app), [Ok]);
    fight(&mut app);
    assert_eq!(heard(&mut app), [Ok]);
    for _ in 0..300 {
        app.step_one_tick();
    }
    assert_eq!(heard(&mut app), [], "nobody is beaten yet");
}

/// Only how many computers there are is answered with the sound of the options.
#[test]
fn choosing_a_fighter_and_a_side_sounds_like_joining() {
    use UiSoundId::{Cancel, Join, Ok};
    let mut app = choose_mode(GameMode::Vs);
    listen(&mut app);
    let person = [(Attack, Join), (Attack, Join), (Right, Ok), (Jump, Cancel)];
    let person = person.into_iter().chain([(Attack, Join), (Attack, Join)]);
    let computer = [(Attack, Ok), (Attack, Join), (Right, Ok), (Jump, Cancel)];
    let computer = computer.into_iter().chain([(Attack, Join), (Attack, Join)]);
    for (key, sound) in person.chain(computer) {
        if phase(&app) == CharSelectPhase::Players && seats(&app) == "r-------" {
            wait_for_computers(&mut app);
        }
        press(&mut app, 0, &[key]);
        // Going from one to the next is silent.
        let expected = if key == Right { vec![] } else { vec![sound] };
        assert_eq!(heard(&mut app), expected, "{} {key:?}", seats(&app));
    }
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
}

#[test]
fn every_option_answers_with_the_same_sound() {
    use MatchOption::{Arena, Difficulty, Exit, ResetAll, ResetRandom};
    for option in [ResetRandom, Arena, Difficulty, ResetAll, Exit] {
        let mut app = versus(&[(0, 1)]);
        press(&mut app, 0, &[Attack, Attack, Right, Attack]);
        choose_option(&mut app, option);
        listen(&mut app);
        press(&mut app, 0, &[Attack]);
        assert_eq!(heard(&mut app), [UiSoundId::Ok], "{option:?}");
    }
}

/// Whoever got further than the stage they began with can go on from there.
#[test]
fn the_options_name_the_stage_that_was_reached() {
    let mut app = choose_mode(GameMode::Stage);
    press(&mut app, 0, &[Attack, Attack]);
    wait_for_computers(&mut app);
    press(&mut app, 0, &[Attack]);
    fight(&mut app);
    app.world.stage_runtime.current_stage_id = 21;
    press_vk(&mut app, VirtualKey::F4);
    app.step_one_tick();
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
    assert_eq!(app.router.char_select.arena_name(&[]), "3");
}

/// The two lines in the upper right corner of the options, without the hint for the keys.
fn music_on_screen(app: &mut Lf2App) -> String {
    app.render();
    let texts = app.renderer.commands().iter().filter_map(|c| match c {
        RenderCommand::DrawText { text, .. } => text.strip_prefix("Music: "),
        _ => None,
    });
    texts.collect()
}

/// Left and right choose the music in every row. It starts with the match.
#[test]
fn left_and_right_choose_the_music() {
    let mut app = versus(&[(0, 0), (1, 0)]);
    assert_eq!(music_on_screen(&mut app), "");
    press(&mut app, 0, &[Attack]);
    choose_option(&mut app, MatchOption::Arena);
    let arena = app.router.char_select.selected_bg_id;
    let mut names = vec![music_on_screen(&mut app)];
    for _ in 0..10 {
        press(&mut app, 0, &[Right]);
        names.push(music_on_screen(&mut app));
    }
    let tracks = [
        "Random",
        "Main Theme",
        "Stage 1",
        "Stage 2",
        "Stage 3",
        "Stage 4",
        "Stage 5",
        "Boss",
        "Final Boss",
        "OFF",
        "Random",
    ];
    assert_eq!(names, tracks);
    assert_eq!(app.router.char_select.selected_bg_id, arena);

    press(&mut app, 1, &[Left, Left]);
    assert_eq!(music_on_screen(&mut app), "Final Boss");
    fight(&mut app);
    assert_eq!(app.audio.bgm.wma_path(), "bgm/boss2.wma");
}

/// Silence begins at once. Once there is music again, it waits for the next occasion.
#[test]
fn music_can_be_turned_off() {
    let mut app = versus(&[(0, 0), (1, 0)]);
    press(&mut app, 0, &[Attack]);
    assert!(app.audio.bgm.is_playing());
    press(&mut app, 0, &[Left]);
    assert!(!app.audio.bgm.is_playing());
    fight(&mut app);
    assert!(!app.audio.bgm.is_playing());

    press_vk(&mut app, VirtualKey::F4);
    app.step_one_tick();
    press(&mut app, 0, &[Right]);
    assert!(!app.audio.bgm.is_playing());
    choose_option(&mut app, MatchOption::Exit);
    press(&mut app, 0, &[Attack]);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
    assert_eq!(app.audio.bgm.wma_path(), "bgm/main.wma");
}

/// The stages bring their own music, so there it is only on or off.
#[test]
fn a_stage_chooses_its_music() {
    let mut app = choose_mode(GameMode::Stage);
    press(&mut app, 0, &[Attack, Attack]);
    wait_for_computers(&mut app);
    press(&mut app, 0, &[Attack]);
    assert_eq!(music_on_screen(&mut app), "ON");
    press(&mut app, 0, &[Right]);
    assert_eq!(music_on_screen(&mut app), "OFF");
    press(&mut app, 0, &[Right]);
    assert_eq!(music_on_screen(&mut app), "ON");
    fight(&mut app);
    assert_eq!(app.audio.bgm.wma_path(), "bgm/stage1.wma");
}

/// Attack is the only key that changes the background and the difficulty, always in one direction.
#[test]
fn attack_changes_the_background_and_the_difficulty() {
    let mut app = versus(&[(0, 0), (1, 0)]);
    press(&mut app, 0, &[Attack]);
    choose_option(&mut app, MatchOption::Arena);
    let listed = app.db.as_ref().unwrap().backgrounds.iter();
    let mut order = vec![-1, 99];
    order.extend(listed.map(|bg| bg.id).filter(|&id| id != 99));
    order.push(-1);
    for (step, &id) in order.iter().enumerate() {
        assert_eq!(
            app.router.char_select.selected_bg_id, id,
            "after {step} presses"
        );
        press(&mut app, 0, &[Attack]);
    }
    press(&mut app, 0, &[Down]);
    let mut levels = vec![app.router.char_select.difficulty];
    for _ in 0..3 {
        press(&mut app, 0, &[Attack]);
        levels.push(app.router.char_select.difficulty);
    }
    assert_eq!(levels, [1, 0, 2, 1]);
}

/// The key that closes the results does not start the next match while it is still down.
#[test]
fn leaving_the_results_does_not_start_another_match() {
    let mut app = versus(&[(0, 1)]);
    press(&mut app, 0, &[Attack, Attack, Right, Attack]);
    fight(&mut app);
    let loser = (1..20).find(|&slot| app.world.pool.exists[slot]).unwrap();
    app.world.pool.slots[loser].hp = 0;
    app.world.round_counter = 144;
    app.send_vk_down(b'J');
    for _ in 0..30 {
        app.step_one_tick();
    }
    assert_eq!(app.router.scene, SceneId::CharSelect);
    app.send_vk_up(b'J');
    app.step_one_tick();
    press(&mut app, 0, &[Attack]);
    assert_eq!(app.router.scene, SceneId::Battle);
}

#[test]
fn the_mouse_can_do_the_same() {
    fn click(app: &mut Lf2App, (x, y): (i32, i32)) {
        app.router.input.on_mouse_move(x as i16, y as i16);
        app.router.input.on_mouse_left(true);
        app.router.input.on_mouse_left(false);
        app.step_one_tick();
    }
    let card = |seat| {
        let (x, y) = lf2_app::CharSelectScene::card_pos(seat);
        (x + 60, y + 60)
    };
    let middle = |area: lf2_render::Rect| (area.x + area.w / 2, area.y + area.h / 2);

    let mut app = choose_mode(GameMode::Vs);
    for _ in 0..3 {
        click(&mut app, card(0));
    }
    assert_eq!(seats(&app), "r-------");
    for _ in 0..5 {
        click(&mut app, card(0));
    }
    assert_eq!(phase(&app), CharSelectPhase::CpuCount);
    // Too few computers cannot be chosen.
    click(&mut app, middle(lf2_app::CharSelectScene::count_area(0)));
    assert_eq!(phase(&app), CharSelectPhase::CpuCount);
    click(&mut app, middle(lf2_app::CharSelectScene::count_area(2)));
    assert_eq!(seats(&app), "rfw-----");
    for seat in [1, 1, 2, 2] {
        click(&mut app, card(seat));
    }
    assert_eq!(phase(&app), CharSelectPhase::MatchOptions);
    click(&mut app, middle(MatchOption::Fight.area()));
    assert_eq!(app.router.scene, SceneId::Battle);
    assert_eq!(teams(&app), [10, 21, 22]);
}
