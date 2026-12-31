//! The championships, played from the title screen with the keys of the players.

use lf2_app::{difficulty_name, Lf2App, SceneId, VISIBLE_MODES};
use lf2_audio::{ui_sound_id, AudioCommand, PcmSample};
use lf2_core::{CtrlAction, Edition, GameMode, UiSoundId, VirtualKey};
use lf2_gameplay::{TournamentController, TournamentRound, TournamentState};
use lf2_render::RenderCommand;
use lf2_testkit::synthetic::synthetic_vfs;
use std::collections::BTreeSet;

const MODES: [GameMode; 2] = [GameMode::OneOnOne, GameMode::TwoOnTwo];
/// Enough for a human to be drawn into every place of the bracket.
const DRAWS: std::ops::Range<u32> = 0..60;

/// Holds a key for some ticks.
fn hold(app: &mut Lf2App, vk: u8, ticks: u32) {
    app.send_vk_down(vk);
    for _ in 0..ticks {
        app.step_one_tick();
    }
    app.send_vk_up(vk);
    app.step_one_tick();
}

fn press(app: &mut Lf2App, vk: u8) {
    hold(app, vk, 1);
}

fn key(app: &Lf2App, player: usize, action: CtrlAction) -> u8 {
    app.router.control_cfg.players[player].keys[action as usize] as u8
}

fn attack(app: &mut Lf2App) {
    let attack = key(app, 0, CtrlAction::Attack);
    press(app, attack);
}

/// Starts a championship in which the contestants of the given rows are humans.
fn championship(mode: GameMode, humans: &[usize], draw: u32) -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    press(&mut app, VirtualKey::Return.as_u8());
    start(&mut app, mode, humans, draw);
    app
}

/// Same, from the screen with the modes.
fn start(app: &mut Lf2App, mode: GameMode, humans: &[usize], draw: u32) {
    assert_eq!(app.router.scene, SceneId::ModeSelect);
    while VISIBLE_MODES[app.router.mode_select.cursor as usize] != mode {
        press(app, VirtualKey::Down.as_u8());
    }
    attack(app);
    assert_eq!(app.router.scene, SceneId::Tournament);

    for row in 0..8 {
        let is_human = |app: &Lf2App| {
            app.world.tournament_mgr.contestants[row].controller == TournamentController::Human
        };
        if is_human(app) != humans.contains(&row) {
            press(app, VirtualKey::Tab.as_u8());
        }
        assert_eq!(is_human(app), humans.contains(&row));
        press(app, VirtualKey::Down.as_u8());
    }
    app.world.rng.reseed(draw);
    // The row below the contestants starts the championship.
    attack(app);
    assert_eq!(app.world.tournament_mgr.state, TournamentState::Shuffle);
    // Two ticks of the draw have passed with the key.
    (2..11).for_each(|_| app.step_one_tick());
    assert_eq!(app.world.tournament_mgr.state, TournamentState::Ladder);
}

/// The sounds that begin in this tick, and whether there is music after it.
fn step(app: &mut Lf2App) -> (Vec<u32>, bool) {
    app.step_one_tick();
    let commands = app.audio.take_stream_commands(false).into_iter();
    let sounds = commands.filter_map(|command| match command {
        AudioCommand::Play(start) => Some(start.sound_id),
        _ => None,
    });
    (sounds.collect(), app.audio.bgm.is_playing())
}

/// Has the sounds of the menus recorded from now on.
fn record(app: &mut Lf2App) {
    for id in [UiSoundId::Ok, UiSoundId::Pass] {
        let sample = PcmSample::new(44_100, 2, vec![1; 2_000]);
        app.audio.insert_sample(ui_sound_id(id), sample);
    }
    app.audio.begin_stream();
}

/// All the text in the picture.
fn texts(app: &mut Lf2App) -> Vec<String> {
    app.render();
    let commands = app.renderer.commands().iter();
    let text = commands.filter_map(|c| match c {
        RenderCommand::DrawText { text, .. } => Some(text.clone()),
        _ => None,
    });
    text.collect()
}

/// Closes the picture of the champions and returns their rows.
fn leave_the_champions(app: &mut Lf2App) -> Vec<i32> {
    let mgr = &app.world.tournament_mgr;
    assert_eq!(mgr.state, TournamentState::Victory);
    let (rows, names): (Vec<_>, Vec<_>) =
        mgr.champions().map(|c| (c.slot_id, c.name.clone())).unzip();
    (0..50).for_each(|_| app.step_one_tick());
    let shown = texts(app);
    assert!(shown.iter().any(|text| text.starts_with("CHAMPION")));
    assert!(names.iter().all(|name| shown.contains(name)));
    attack(app);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
    rows
}

/// Lets the computers play until a human has to. Returns whether one has to.
fn next_match(app: &mut Lf2App) -> bool {
    for _ in 0..16 {
        assert_eq!(app.router.scene, SceneId::Tournament);
        if app.world.tournament_mgr.state == TournamentState::Victory {
            return false;
        }
        attack(app);
        if app.router.scene == SceneId::Battle {
            return true;
        }
    }
    panic!("the championship does not end");
}

/// The object slot of a contestant.
fn slot_of(app: &Lf2App, contestant: i32) -> usize {
    let seats = &app.world.tournament_active_match.as_ref().unwrap().seats;
    let seat = seats
        .iter()
        .position(|seat| seat.is_some_and(|s| s.contestant == contestant));
    let world = &app.world;
    (0..world.pool.exists.len())
        .find(|&slot| world.pool.exists[slot] && world.seat_in_slot(slot) == seat)
        .unwrap()
}

/// The contestants of the match, the first team first.
fn teams(app: &Lf2App) -> [Vec<i32>; 2] {
    let m = app.world.tournament_active_match.as_ref().unwrap();
    [m.team1_slots.clone(), m.team2_slots.clone()]
}

/// Checks that each human in the match walks with their own keys, and with no others.
///
/// `player_of` gives the player from 0 for a contestant.
fn check_keys(app: &mut Lf2App, humans: &[usize], player_of: impl Fn(usize) -> usize) {
    let playing = teams(app).concat();
    let humans = humans
        .iter()
        .filter(|&&human| playing.contains(&(human as i32)));
    for &human in humans {
        let slot = slot_of(app, human as i32);
        let own = player_of(human);
        assert_eq!(app.world.human_seat_in_slot(slot), Some(own));
        for player in (0..4).filter(|&p| p != own).chain([own]) {
            let before = app.world.pool.slots[slot].x;
            let right = key(app, player, CtrlAction::Right);
            hold(app, right, 4);
            let walked = app.world.pool.slots[slot].x > before;
            assert_eq!(
                walked,
                player == own,
                "contestant {human}, keys of player {player}"
            );
        }
    }
}

/// Decides the match and closes the score board. The fighters keep `health`: what they have, and
/// what they can recover.
fn finish(app: &mut Lf2App, health: impl Fn(i32) -> (i32, i32)) {
    let set_health = |app: &mut Lf2App| {
        for contestant in teams(app).concat() {
            let slot = slot_of(app, contestant);
            let fighter = &mut app.world.pool.slots[slot];
            (fighter.hp, fighter.dark_hp) = health(contestant);
            if fighter.hp < 1 {
                // The test data has no frames for falling, so they would still hit somebody.
                fighter.x_position = 2300.0;
            }
        }
    };
    set_health(app);
    // From the next tick on, attack closes the score board.
    while app.world.round_counter < 143 {
        app.step_one_tick();
    }
    set_health(app);
    assert_eq!(app.router.scene, SceneId::Battle);
    // Whoever keeps the key down does not start the next match with it.
    let progress = |app: &Lf2App| -> Vec<i32> {
        let contestants = &app.world.tournament_mgr.contestants;
        contestants.iter().map(|c| c.progress).collect()
    };
    let human = (0..8).find_map(|slot| app.world.human_seat_in_slot(slot));
    let attack = key(app, human.unwrap(), CtrlAction::Attack);
    app.send_vk_down(attack);
    for _ in 0..10 {
        if app.router.scene == SceneId::Battle {
            app.step_one_tick();
        }
    }
    assert_eq!(app.router.scene, SceneId::Tournament);
    let after = progress(app);
    for _ in 0..10 {
        // The keyboard repeats a key that is held.
        app.send_vk_down(attack);
        app.step_one_tick();
    }
    assert_eq!(app.router.scene, SceneId::Tournament);
    assert_eq!(progress(app), after);
    app.send_vk_up(attack);
    app.step_one_tick();
}

#[test]
fn the_only_human_has_the_keys_of_player_1_up_to_the_final() {
    for mode in MODES {
        let mut places = BTreeSet::new();
        for draw in DRAWS {
            let mut app = championship(mode, &[0], draw);
            let mut health = 500;
            let mut rounds = Vec::new();
            while next_match(&mut app) {
                let mgr = &app.world.tournament_mgr;
                rounds.push(mgr.current_round);
                let [first, second] = teams(&app);
                let place = [&first[..], &second[..]].concat();
                places.insert(place.iter().position(|&c| c == 0).unwrap());

                let fighter = &app.world.pool.slots[slot_of(&app, 0)];
                assert_eq!(
                    (fighter.hp, fighter.dark_hp, fighter.max_hp),
                    (health, health, health)
                );
                assert_eq!(app.world.mode, mode);
                assert!(!app.can_rematch());

                check_keys(&mut app, &[0], |_| 0);

                health -= 100;
                let own_team = if first.contains(&0) { first } else { second };
                finish(&mut app, |contestant| {
                    if own_team.contains(&contestant) {
                        (health - 20, health)
                    } else {
                        (0, 0)
                    }
                });
            }
            let all = [
                TournamentRound::Preliminary,
                TournamentRound::SemiFinal,
                TournamentRound::Final,
            ];
            let skipped = usize::from(mode == GameMode::TwoOnTwo);
            assert_eq!(rounds, all[skipped..]);
            let winner = &app.world.tournament_mgr.contestants[0];
            assert_eq!((winner.progress, winner.hp), (7, health));
            assert!(leave_the_champions(&mut app).contains(&0));
        }
        let expected = if mode == GameMode::TwoOnTwo { 4 } else { 2 };
        assert_eq!(places, (0..expected).collect(), "{mode:?}");
    }
}

/// `0x00432ab0` in state `0x1d`, `0x00434ab0` in state `0x81`: the music stops for the fanfare, and
/// only then the champions are shown. It is the same whether a player or a computer has won.
#[test]
fn the_fanfare_is_for_the_champions() {
    let shows = |app: &mut Lf2App| texts(app).iter().any(|text| text.starts_with("CHAMPION"));
    for mode in MODES {
        for humans in [&[][..], &[0]] {
            let mut app = championship(mode, humans, 0);
            app.audio.bgm.play("bgm/main.wma");
            record(&mut app);
            while next_match(&mut app) {
                let [first, second] = teams(&app);
                let own_team = if first.contains(&0) { first } else { second };
                let wins = |c| own_team.contains(&c);
                finish(&mut app, |c| if wins(c) { (300, 300) } else { (0, 0) });
            }
            // Nobody hears it before.
            let pass = ui_sound_id(UiSoundId::Pass);
            let (mut ticks, mut heard) = (0, Vec::new());
            while !shows(&mut app) {
                let (sounds, music) = step(&mut app);
                assert_eq!(music, !sounds.contains(&pass));
                heard.extend(sounds);
                ticks += 1;
                assert!(ticks <= 21, "{mode:?} {humans:?}");
            }
            assert_eq!(heard.last(), Some(&pass), "{mode:?} {humans:?}");
            assert_eq!(heard.iter().filter(|&&sound| sound == pass).count(), 1);
            // Not even a key that is pressed too early leaves them, and nothing sounds again.
            for _ in 0..3 {
                attack(&mut app);
                assert_eq!(app.router.scene, SceneId::Tournament);
            }
            assert_eq!(step(&mut app), (vec![], false));
            leave_the_champions(&mut app);
            assert!(app.audio.bgm.is_playing());
        }
    }
}

/// `0x0043351c`, `0x004356a6`: everybody changes places for 11 ticks, with a sound in every fifth.
#[test]
fn the_draw_can_be_seen_and_heard() {
    for mode in MODES {
        let mut app = championship(mode, &[], 0);
        app.router.change_scene(SceneId::ModeSelect, None);
        attack(&mut app);
        press(&mut app, VirtualKey::Up.as_u8());
        record(&mut app);
        let attack = key(&app, 0, CtrlAction::Attack);
        app.send_vk_down(attack);
        let mut places = Vec::new();
        for tick in 1..=11 {
            // Whoever presses the key again does not start a match with it.
            if tick % 3 == 0 {
                app.send_vk_down(attack);
            } else if tick % 3 == 2 {
                app.send_vk_up(attack);
            }
            let ok = matches!(tick, 1 | 5 | 10);
            let expected = if ok {
                vec![ui_sound_id(UiSoundId::Ok)]
            } else {
                vec![]
            };
            assert_eq!(step(&mut app).0, expected, "{mode:?} tick {tick}");
            assert!(app.needs_render());
            app.render();
            let mgr = &app.world.tournament_mgr;
            assert_eq!(mgr.state == TournamentState::Ladder, tick == 11);
            places.push(mgr.seed_order.clone());
        }
        places.dedup();
        assert_eq!(places.len(), 11);
        assert_eq!(app.router.scene, SceneId::Tournament);
    }
}

#[test]
fn several_humans_have_the_keys_of_the_players_in_their_order() {
    // The first computer is in front of all humans, and one is between them.
    let humans = [1, 2, 5];
    let player_of = |contestant| humans.iter().position(|&h| h == contestant).unwrap();
    for mode in MODES {
        let mut met = false;
        for draw in DRAWS {
            let mut app = championship(mode, &humans, draw);
            while next_match(&mut app) {
                check_keys(&mut app, &humans, player_of);
                let [first, second] = teams(&app);
                let has_human = |team: &[i32]| team.iter().any(|&c| humans.contains(&(c as usize)));
                met |= has_human(&first) && has_human(&second);
                finish(&mut app, |contestant| {
                    if first.contains(&contestant) {
                        (300, 300)
                    } else {
                        (0, 0)
                    }
                });
            }
        }
        assert!(met, "no humans met in {mode:?}");
    }
}

#[test]
fn whoever_loses_is_out_and_the_computers_go_on() {
    for mode in MODES {
        let mut app = championship(mode, &[0], 1);
        assert!(next_match(&mut app));
        let [first, second] = teams(&app);
        let own_team = if first.contains(&0) { first } else { second };
        finish(&mut app, |contestant| {
            if own_team.contains(&contestant) {
                (0, 0)
            } else {
                (300, 300)
            }
        });
        assert!(!next_match(&mut app));
        let champions = leave_the_champions(&mut app);
        assert!(!champions.iter().any(|c| own_team.contains(c)));

        // The next one starts from scratch.
        start(&mut app, mode, &[0], 2);
        let contestants = &app.world.tournament_mgr.contestants;
        let round = app.world.tournament_mgr.current_round as i32;
        assert!(contestants
            .iter()
            .all(|c| (c.hp, c.progress) == (500, round)));
        assert!(next_match(&mut app));
        check_keys(&mut app, &[0], |_| 0);
    }
}

/// Original: `0x00434ab0` in state `0x80`.
#[test]
fn a_partner_who_fell_goes_on_with_half_of_their_health() {
    let mut app = championship(GameMode::TwoOnTwo, &[0], 1);
    assert!(next_match(&mut app));
    let [first, second] = teams(&app);
    let own_team = if first.contains(&0) { first } else { second };
    let partner = *own_team.iter().find(|&&c| c != 0).unwrap();
    finish(&mut app, |contestant| match contestant {
        0 => (200, 260),
        _ if contestant == partner => (0, 120),
        _ => (0, 0),
    });
    let hp = |c: i32| app.world.tournament_mgr.contestants[c as usize].hp;
    assert_eq!((hp(0), hp(partner)), (260, 60));
}

#[test]
fn a_human_goes_on_after_another_has_lost() {
    for draw in 1..=6 {
        let mut app = championship(GameMode::OneOnOne, &[0, 3], draw);
        let (mut lost, mut won) = (0, 0);
        while next_match(&mut app) {
            let playing = teams(&app).concat();
            lost += i32::from(playing.contains(&0));
            won += i32::from(playing.contains(&3));
            check_keys(&mut app, &[0, 3], |human| usize::from(human == 3));
            let wins = |c| c == 3 || c != 0 && !playing.contains(&3);
            finish(&mut app, |c| if wins(c) { (300, 300) } else { (0, 0) });
        }
        assert_eq!((lost, won), (1, 3));
        assert_eq!(leave_the_champions(&mut app), [3]);
    }
}

/// Original: `0x0044d0a0`.
#[test]
fn whoever_can_turn_into_somebody_still_can_in_the_next_match() {
    let mut app = championship(GameMode::OneOnOne, &[0], 1);
    let mut before = -1;
    for learned in [Some(5), None, None] {
        assert!(next_match(&mut app));
        let slot = slot_of(&app, 0);
        let fighter = &mut app.world.pool.slots[slot];
        assert_eq!(fighter.transformed_to_id, before);
        before = learned.unwrap_or(before);
        fighter.transformed_to_id = before;
        finish(&mut app, |c| if c == 0 { (300, 300) } else { (0, 0) });
    }
    assert!(!next_match(&mut app));
}

/// Original: a coin decides, `0x00432ab0` in state `0x1c` and `0x00434ab0` in state `0x80`.
#[test]
fn somebody_goes_on_when_everybody_falls() {
    for mode in MODES {
        let winners: BTreeSet<bool> = (0..20)
            .map(|draw| {
                let mut app = championship(mode, &[0], draw);
                assert!(next_match(&mut app));
                let [first, second] = teams(&app);
                finish(&mut app, |_| (0, 0));
                let mgr = &app.world.tournament_mgr;
                let went_on = |team: &[i32]| {
                    let progress = |&c: &i32| mgr.contestants[c as usize].progress;
                    team.iter().map(progress).max()
                        == mgr.contestants.iter().map(|c| c.progress).max()
                };
                assert_ne!(went_on(&first), went_on(&second));
                went_on(&first)
            })
            .collect();
        assert_eq!(winners.len(), 2, "{mode:?}");
    }
}

#[test]
fn a_match_has_the_difficulty_that_the_bracket_shows() {
    let mut app = championship(GameMode::OneOnOne, &[0], 1);
    let before = app.world.tournament_mgr.difficulty as i32;
    press(&mut app, VirtualKey::Right.as_u8());
    let chosen = app.world.tournament_mgr.difficulty as i32;
    assert_ne!(chosen, before);
    let text = format!("Difficulty: {}", difficulty_name(chosen));
    assert!(texts(&mut app).contains(&text));
    assert!(next_match(&mut app));
    assert_eq!(app.world.difficulty, chosen);
}

/// Lines connect every two rows, so these have to meet.
#[test]
fn the_table_shows_who_plays_against_whom() {
    for (mode, in_match) in [(GameMode::OneOnOne, 2), (GameMode::TwoOnTwo, 4)] {
        for draw in 1..=4 {
            let mut app = championship(mode, &[0], draw);
            let rows: Vec<i32> = (texts(&mut app).iter())
                .filter_map(|text| text.strip_prefix("Slot ")?.split(' ').next()?.parse().ok())
                .map(|number: i32| number - 1)
                .collect();
            assert!(next_match(&mut app));
            let m = app.world.tournament_active_match.as_ref().unwrap();
            let playing = [&m.team1_slots[..], &m.team2_slots[..]].concat();
            assert!(rows.chunks(in_match).any(|together| together == playing));
        }
    }
}

#[test]
fn f4_leaves_the_championship() {
    let mut app = championship(GameMode::OneOnOne, &[0], 1);
    assert!(next_match(&mut app));
    hold(&mut app, VirtualKey::F4.as_u8(), 3);
    assert_eq!(app.router.scene, SceneId::ModeSelect);
}

/// The web page can start a match at any time.
#[test]
fn another_match_does_not_belong_to_the_championship() {
    let mut app = championship(GameMode::OneOnOne, &[0], 1);
    assert!(next_match(&mut app));
    finish(&mut app, |c| if c == 0 { (300, 300) } else { (0, 0) });
    assert!(next_match(&mut app));
    app.quick_vs(1, 2, -1);
    assert_eq!(app.world.mode, GameMode::Vs);
    let healthy = |slot: usize| app.world.pool.slots[slot].hp == 500;
    assert!(healthy(0) && healthy(1));
    assert_eq!(app.world.tournament_active_match, None);
}
