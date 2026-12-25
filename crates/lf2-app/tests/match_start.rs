//! Where the fighters go when a match starts, and what follows from it.
//!
//! The matches begin where players begin them: in the menu, or in an online room. Tests that set up
//! a world by hand choose the object slots themselves and cannot notice a change of these rules.
//!
//! **The object slots differ from the original.** The original puts the human of seat N into slot N
//! and the computer of seat N into slot N + 10, and `owner` (offset `0x354`) is that slot. See
//! `0x00429730` for versus, stage, survival and demo, `0x00438b40` for battle mode and `0x00432ab0`
//! for the championship. The port fills the slots from 0 without gaps, humans and computers alike,
//! and keeps the seat in `owner`. Checks copied from the original that take a slot below 8 or 10
//! for a human therefore misjudge computers.
//!
//! The assertions describe the port as it is. Wherever the original does something else, a comment
//! that starts with "Original:" says what to expect instead.

use lf2_app::{CharSelectPhase, Lf2App, MatchOption, SceneId, SeatStep, VISIBLE_MODES};
use lf2_core::{CtrlAction, Edition, GameMode, VirtualKey, TYPE_CHARACTER};
use lf2_data::encrypt_dat;
use lf2_render::RenderCommand;
use lf2_testkit::synthetic::synthetic_vfs;

const DAVIS: u32 = 11;
const FIREN: u32 = 7;
const FREEZE: u32 = 8;
const FIRZEN: u32 = 51;

const STANDING: u32 = 0;
const RUNNING: u32 = 9;
const PUNCH: u32 = 60;
const LYING: u32 = 230;

fn app() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    // One enemy who never gets near the fighters.
    let stages: String = [0, 1, 50]
        .map(|id| {
            format!("<stage> id: {id}\n<phase> bound: 2400\n  id: 5 hp: 500 x: 2300\n<phase_end>\n<stage_end>\n")
        })
        .concat();
    app.vfs
        .write_file("data/stage.dat", encrypt_dat(stages.as_bytes()));
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    app
}

/// Presses and releases a key, then runs the tick that sees it.
fn press(app: &mut Lf2App, vk: u8) {
    app.send_vk_down(vk);
    app.send_vk_up(vk);
    app.step_one_tick();
}

fn press_action(app: &mut Lf2App, seat: usize, action: CtrlAction) {
    let vk = app.router.control_cfg.players[seat].keys[action as usize];
    press(app, vk as u8);
}

/// Goes from the title screen to the character selection of `mode`, or whatever the mode has there.
fn choose_mode(mode: GameMode) -> Lf2App {
    let mut app = app();
    press(&mut app, VirtualKey::Return.as_u8());
    assert_eq!(app.router.scene, SceneId::ModeSelect);
    let row = VISIBLE_MODES.iter().position(|&m| m == mode).unwrap();
    for _ in 0..row {
        press_action(&mut app, 0, CtrlAction::Down);
    }
    press_action(&mut app, 0, CtrlAction::Attack);
    app
}

/// Confirms the fighter of a seat and, in versus mode, puts it into team 1 or 2 by turns. The last
/// computer takes the other team if everybody else is on the same side.
fn choose(app: &mut Lf2App, seat: usize, player: usize) {
    press_action(app, player, CtrlAction::Attack);
    let char_select = &app.router.char_select;
    if char_select.selected_mode == GameMode::Stage {
        return;
    }
    if char_select.selected_mode == GameMode::Vs {
        for _ in 0..5 {
            if app.router.char_select.slots[seat].team != 1 + seat as i32 % 2 {
                press_action(app, player, CtrlAction::Right);
            }
        }
    }
    press_action(app, player, CtrlAction::Attack);
}

/// Lets `humans` join, given by the number of the seat from 0, and waits for the next question.
fn join(app: &mut Lf2App, humans: &[usize]) {
    assert_eq!(app.router.scene, SceneId::CharSelect);
    for &seat in humans {
        press_action(app, seat, CtrlAction::Attack);
    }
    for &seat in humans {
        choose(app, seat, seat);
    }
    while app.router.char_select.phase == CharSelectPhase::Players {
        app.step_one_tick();
    }
}

/// Answers the question for the number of computers and chooses for each of them.
fn add_computers(app: &mut Lf2App, count: i32) {
    assert_eq!(app.router.char_select.phase, CharSelectPhase::CpuCount);
    let more = count - app.router.char_select.cpu_count;
    let key = if more < 0 {
        VirtualKey::Left
    } else {
        VirtualKey::Right
    };
    for _ in 0..more.abs() {
        press(app, key.as_u8());
    }
    press(app, VirtualKey::Return.as_u8());
    let player = app
        .router
        .char_select
        .slots
        .iter()
        .position(|s| s.joined && s.is_human);
    for seat in 0..8 {
        if app.router.char_select.seat_step(seat) == SeatStep::Fighter {
            choose(app, seat, player.unwrap());
        }
    }
}

/// Confirms "Fight!", the first of the match options.
fn fight(app: &mut Lf2App) {
    assert_eq!(app.router.char_select.phase, CharSelectPhase::MatchOptions);
    while app.router.char_select.option != MatchOption::Fight {
        press(app, VirtualKey::Up.as_u8());
    }
    press(app, VirtualKey::Return.as_u8());
    assert_eq!(app.router.scene, SceneId::Battle);
}

fn versus(humans: &[usize], computers: i32) -> Lf2App {
    let mut app = choose_mode(GameMode::Vs);
    join(&mut app, humans);
    add_computers(&mut app, computers);
    fight(&mut app);
    app
}

/// Starts stage 1 (`map` 0) or survival mode (`map` 50) in an online room, on the first seat.
///
/// A room seats its members first and its computers after them.
fn online_stage(map: i32, humans: usize, computers: usize) -> Lf2App {
    let mut app = app();
    let slots = std::array::from_fn(|seat| match seat {
        _ if seat < humans => DAVIS | 1 << 16,
        _ if seat < humans + computers => DAVIS | 1 << 16 | 1 << 24,
        _ => 0,
    });
    let mode = if map == 50 { 2 } else { 1 };
    assert!(app.online_begin(mode, map, 1, 7, 0, slots));
    app
}

/// Everyone who entered the match from a seat, in the order of the score board.
///
/// Each line gives the object slot, `owner`, the team, the name tag and the label on the score board.
fn lineup(app: &mut Lf2App) -> Vec<String> {
    let db = app.db.as_ref().unwrap();
    let pool = &mut app.world.pool;
    let fighters: Vec<usize> = (0..pool.exists.len())
        .filter(|&slot| {
            let fighter = &pool.slots[slot];
            let file = db.file(fighter.file_idx);
            // The enemies of a stage are team 5.
            pool.exists[slot]
                && file.is_some_and(|f| f.obj_type == TYPE_CHARACTER)
                && fighter.team != 5
        })
        .collect();
    for (place, &slot) in fighters.iter().enumerate() {
        let fighter = &mut pool.slots[slot];
        // Far enough apart to tell whose name tag it is, and a number to recognize the row.
        fighter.x = 50 + 90 * place as i32;
        fighter.kills = 100 + slot as u32;
    }
    app.world.round_counter = 150;
    app.render();

    let commands = app.renderer.commands();
    let tag_of = |slot: usize| {
        let fighter = &app.world.pool.slots[slot];
        let mut tags = commands.iter().filter_map(|c| match c {
            RenderCommand::DrawText { text, x, y, .. } => {
                let center = x + text.len() as i32 * 9 / 2;
                (center == fighter.x && *y == fighter.z + 3).then_some(text)
            }
            _ => None,
        });
        let tag = tags.next().expect("every fighter has a name tag");
        assert_eq!(tags.next(), None);
        tag
    };
    let rows = commands.windows(2).filter_map(|pair| match pair {
        [RenderCommand::DrawText { text, x: 0xce, .. }, RenderCommand::DrawTextOpaque { text: kills, .. }] => {
            Some((text, kills.parse::<usize>().unwrap() - 100))
        }
        _ => None,
    });
    let lines: Vec<String> = rows
        .map(|(label, slot)| {
            let fighter = &app.world.pool.slots[slot];
            let (owner, team) = (fighter.owner, fighter.team);
            let tag = tag_of(slot);
            format!("slot {slot} owner {owner} team {team}: {tag}, {label}")
        })
        .collect();
    assert_eq!(lines.len(), fighters.len());
    lines
}

/// Where the fighter of a seat is, by the rules of the port and of the original alike.
fn slot_of_seat(app: &Lf2App, seat: i32) -> usize {
    let pool = &app.world.pool;
    (0..18)
        .find(|&slot| pool.exists[slot] && pool.slots[slot].owner % 10 == seat)
        .unwrap()
}

#[test]
fn versus_mode() {
    assert_eq!(
        lineup(&mut versus(&[0], 1)),
        [
            "slot 0 owner 0 team 1: 1P, P1",
            // Original: slot 11 owner 11.
            "slot 1 owner 1 team 2: Com, Com",
        ]
    );
    // Seats without a player stay empty.
    assert_eq!(
        lineup(&mut versus(&[0, 2, 3], 0)),
        [
            "slot 0 owner 0 team 1: 1P, P1",
            // Original: slot 2 owner 2.
            "slot 1 owner 2 team 1: 3P, P3",
            // Original: slot 3 owner 3.
            "slot 2 owner 3 team 2: 4P, P4",
        ]
    );
    // Computers take the first empty seats, which can be in front of the humans.
    assert_eq!(
        lineup(&mut versus(&[2], 1)),
        [
            // Original: slot 10 owner 10.
            "slot 0 owner 0 team 2: Com, Com",
            // Original: slot 2 owner 2.
            "slot 1 owner 2 team 1: 3P, P3",
        ]
    );
    assert_eq!(
        lineup(&mut versus(&[1, 3], 3)),
        [
            // Original: slot 10 owner 10.
            "slot 0 owner 0 team 1: Com, Com",
            "slot 1 owner 1 team 2: 2P, P2",
            // Original: slot 12 owner 12.
            "slot 2 owner 2 team 1: Com, Com",
            "slot 3 owner 3 team 2: 4P, P4",
            // Original: slot 14 owner 14.
            "slot 4 owner 4 team 1: Com, Com",
        ]
    );
}

/// The fighters start at random places in the middle of the arena, facing right, with little mana.
/// On a stage they come from the left with all of it (`0x00429730`).
#[test]
fn places_and_mana_at_the_start() {
    for mode in [GameMode::Vs, GameMode::Stage] {
        let mut app = choose_mode(mode);
        join(&mut app, &[1, 2]);
        add_computers(&mut app, 2);
        app.router.char_select.selected_bg_id = app.db.as_ref().unwrap().backgrounds[0].id;
        let mut rng = app.world.rng.clone();
        fight(&mut app);

        let world = &app.world;
        let (width, depth) = (world.bg_width, world.bg_zmax - world.bg_zmin);
        // Seat by seat, humans and computers alike: first `x`, then `z`.
        let mut places = [0; 4].map(|_| {
            let x = width / 4 + rng.next(0, width / 2);
            (x, world.bg_zmin + rng.next(0, depth))
        });
        if mode == GameMode::Stage {
            for (x, _) in &mut places {
                *x = 50 + rng.next(0, 30);
            }
        }
        let fighters = &world.pool.slots[..4];
        assert_eq!(
            [0, 1, 2, 3].map(|slot| (fighters[slot].x, fighters[slot].z)),
            places
        );
        for fighter in fighters {
            assert_eq!(fighter.x_position, f64::from(fighter.x));
            assert_eq!(fighter.z_position, f64::from(fighter.z));
            assert_eq!((fighter.y, fighter.facing), (0, 0));
            let mana = if mode == GameMode::Vs { 200 } else { 500 };
            assert_eq!((fighter.hp, fighter.mp), (500, mana));
        }
    }
}

#[test]
fn stage_and_survival_mode() {
    let mut stage = choose_mode(GameMode::Stage);
    join(&mut stage, &[0, 2]);
    add_computers(&mut stage, 1);
    fight(&mut stage);
    assert_eq!(stage.world.mode, GameMode::Stage);
    assert!(!stage.world.is_survival_stage);
    assert_eq!(
        lineup(&mut stage),
        [
            "slot 0 owner 0 team 1: 1P, P1",
            // Original: slot 11 owner 11.
            "slot 1 owner 1 team 1: Com, Com",
            "slot 2 owner 2 team 1: 3P, P3",
        ]
    );

    let mut survival = choose_mode(GameMode::Stage);
    join(&mut survival, &[1]);
    add_computers(&mut survival, 0);
    press(&mut survival, VirtualKey::Down.as_u8());
    // The entry after the five stages.
    for _ in 0..5 {
        press(&mut survival, VirtualKey::Return.as_u8());
    }
    fight(&mut survival);
    assert!(survival.world.is_survival_stage);
    // Original: slot 1 owner 1.
    assert_eq!(lineup(&mut survival), ["slot 0 owner 1 team 1: 2P, P2"]);

    for map in [0, 50] {
        let mut room = online_stage(map, 2, 2);
        assert_eq!(room.world.is_survival_stage, map == 50);
        assert_eq!(
            lineup(&mut room),
            [
                "slot 0 owner 0 team 1: 1P, P1",
                "slot 1 owner 1 team 1: 2P, P2",
                // Original: slot 12 owner 12.
                "slot 2 owner 2 team 1: Com, Com",
                // Original: slot 13 owner 13.
                "slot 3 owner 3 team 1: Com, Com",
            ]
        );
    }
}

#[test]
fn battle_mode() {
    let mut app = choose_mode(GameMode::Battle);
    join(&mut app, &[1]);
    add_computers(&mut app, 2);
    assert_eq!(app.router.scene, SceneId::BattleSetup);
    // "Fight!" is the last row, and the first of the options that it leads to.
    press(&mut app, VirtualKey::Up.as_u8());
    press_action(&mut app, 1, CtrlAction::Attack);
    press(&mut app, VirtualKey::Up.as_u8());
    press(&mut app, VirtualKey::Up.as_u8());
    press_action(&mut app, 1, CtrlAction::Attack);
    assert_eq!(app.router.scene, SceneId::Battle);
    assert_eq!(app.world.mode, GameMode::Battle);
    // The first four seats start in team 1, but the last computer cannot stay there with everyone.
    assert_eq!(
        lineup(&mut app),
        [
            // Original: slot 10 owner 10.
            "slot 0 owner 0 team 1: Com, Com",
            "slot 1 owner 1 team 1: 2P, P2",
            // Original: slot 12 owner 12.
            "slot 2 owner 2 team 2: Com, Com",
        ]
    );
}

#[test]
fn modes_that_choose_the_fighters_themselves() {
    // Original: up to eight computers in the slots 10 to 17, in teams drawn at random.
    assert_eq!(
        lineup(&mut choose_mode(GameMode::Demo)),
        [
            "slot 0 owner 0 team 1: Com, Com",
            "slot 1 owner 1 team 2: Com, Com",
            "slot 2 owner 2 team 1: Com, Com",
            "slot 3 owner 3 team 2: Com, Com",
        ]
    );

    let mut championship = choose_mode(GameMode::OneOnOne);
    assert_eq!(championship.router.scene, SceneId::Tournament);
    // The row below the contestants starts the championship. Each further press runs one match.
    press(&mut championship, VirtualKey::Up.as_u8());
    for _ in 0..8 {
        press_action(&mut championship, 0, CtrlAction::Attack);
        if championship.router.scene == SceneId::Battle {
            break;
        }
    }
    assert_eq!(
        lineup(&mut championship),
        [
            // The human keeps the first seat on either side of the bracket, see `championship.rs`.
            // Original: the computer has slot 11 owner 11. The team is 10 + the place in the bracket.
            "slot 0 owner 0 team 2: 1P, P1",
            "slot 1 owner 1 team 1: Com, Com",
        ]
    );
}

/// The human is Firen, the computer in the third seat Freeze. Both are weak enough to fuse.
fn firen_and_computer_freeze() -> (Lf2App, usize, usize) {
    let mut app = versus(&[0], 2);
    let (firen, freeze) = (slot_of_seat(&app, 0), slot_of_seat(&app, 2));
    let db = app.db.as_ref().unwrap();
    let pool = &mut app.world.pool;
    for (slot, id) in [(firen, FIREN), (freeze, FREEZE)] {
        pool.slots[slot].file_idx = db.file_idx_by_id(id).unwrap();
        pool.slots[slot].hp = 100;
    }
    assert_eq!(pool.slots[firen].team, pool.slots[freeze].team);
    // The enemy is ahead of both, so that the computer has no reason to turn around.
    let enemy = slot_of_seat(&app, 1);
    let enemy = &mut app.world.pool.slots[enemy];
    (enemy.x, enemy.x_position) = (1500, 1500.0);
    (enemy.z, enemy.z_position) = (400, 400.0);
    (app, firen, freeze)
}

/// Runs one tick with the two next to each other and returns the slot of Firzen, if they fused.
fn fuse(app: &mut Lf2App, fighters: [(usize, u32, i32); 2]) -> Option<usize> {
    for (slot, frame, x) in fighters {
        let fighter = &mut app.world.pool.slots[slot];
        fighter.frame_id1 = frame;
        fighter.facing = 0;
        fighter.x = x;
        fighter.x_position = f64::from(x);
        fighter.z = 400;
        fighter.z_position = 400.0;
    }
    app.step_one_tick();
    let firzen = app.db.as_ref().unwrap().file_idx_by_id(FIRZEN).unwrap();
    let pool = &app.world.pool;
    (0..20).find(|&slot| pool.exists[slot] && pool.slots[slot].file_idx == firzen)
}

/// Fusion (`0x004064d0`) is meant to be started by a human, and to be easy with a computer ally.
#[test]
fn a_computer_ally_has_to_run_to_fuse_and_can_take_over_firzen() {
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let fused = fuse(&mut app, [(firen, RUNNING, 600), (freeze, STANDING, 590)]);
    // Original: `Some(firen)`. It is enough that the human runs.
    assert_eq!(fused, None);

    // With both of them running, the one on the right starts the fusion and controls Firzen.
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let fused = fuse(&mut app, [(firen, RUNNING, 600), (freeze, RUNNING, 590)]);
    assert_eq!(fused, Some(firen));
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let fused = fuse(&mut app, [(firen, RUNNING, 590), (freeze, RUNNING, 600)]);
    // Original: `Some(firen)`. A computer never starts a fusion, so the human always has control.
    assert_eq!(fused, Some(freeze));
}

/// F7 in stage mode (`0x0041bc90`) heals the slots below 8 in team 1.
#[test]
fn f7_in_stage_mode_heals_computer_allies_too() {
    let mut app = choose_mode(GameMode::Stage);
    app.unlock_lf2net();
    join(&mut app, &[0]);
    add_computers(&mut app, 1);
    fight(&mut app);
    let (human, computer) = (slot_of_seat(&app, 0), slot_of_seat(&app, 1));
    for slot in [human, computer] {
        app.world.pool.slots[slot].hp = 100;
    }
    app.send_vk_down(VirtualKey::F7.as_u8());
    app.send_vk_up(VirtualKey::F7.as_u8());
    for _ in 0..2 {
        app.step_one_tick();
    }
    assert_eq!(app.world.f7_uses, 1);
    assert_eq!(app.world.pool.slots[human].hp, 500);
    // Original: 100.
    assert_eq!(app.world.pool.slots[computer].hp, 500);
}

/// In stage mode, computer allies wait for the leading human (`0x004094b0`, the slots below 10).
#[test]
fn a_computer_ally_mistakes_another_computer_for_the_human_to_follow() {
    /// Whether a computer runs on towards the enemy, far ahead of the human.
    fn runs_on(with_company: bool) -> bool {
        let mut app = online_stage(0, 1, 2);
        let [human, computer, other] = [0, 1, 2].map(|seat| slot_of_seat(&app, seat));
        app.world.pool.exists[other] = with_company;
        let mut advanced = 0;
        for tick in 0..60 {
            for (slot, x) in [(human, 100), (computer, 900), (other, 950)] {
                let fighter = &mut app.world.pool.slots[slot];
                fighter.frame_id1 = STANDING;
                fighter.facing = 0;
                fighter.x = x;
                fighter.x_position = f64::from(x);
            }
            assert_eq!(app.online_step(tick + 1, [0; 4]), 1);
            advanced += i32::from(app.world.pool.slots[computer].click_right);
        }
        advanced > 0
    }
    assert!(!runs_on(false));
    // Original: false. The other computer is not a human, however far ahead it is.
    assert!(runs_on(true));
}

/// Damage and kills are counted in the slot that `owner` names. In the port that is the seat, which
/// is another slot if there are empty seats before it.
#[test]
fn the_score_goes_to_the_wrong_fighter_after_an_empty_seat() {
    let mut app = versus(&[0, 2, 3], 0);
    let [victim, attacker, bystander] = [0, 2, 3].map(|seat| slot_of_seat(&app, seat));
    app.world.pool.slots[victim].team = 2;
    for (slot, x) in [(victim, 600), (attacker, 550), (bystander, 1500)] {
        let fighter = &mut app.world.pool.slots[slot];
        fighter.blink_time = 0;
        fighter.facing = 0;
        fighter.x = x;
        fighter.x_position = f64::from(x);
        fighter.z = 400;
        fighter.z_position = 400.0;
    }
    app.world.pool.slots[attacker].frame_id1 = PUNCH;
    for _ in 0..3 {
        app.step_one_tick();
    }
    let slots = &app.world.pool.slots;
    assert_eq!(slots[victim].hp_lost, 30);
    // Original: 30 for the attacker, 0 for the bystander.
    assert_eq!(slots[attacker].total_attack, 0);
    assert_eq!(slots[bystander].total_attack, 30);
}

/// Whoever fell gets up at the start of the next stage, and everyone still has their own keys. If all
/// of them fell, an ally who won the stage is enough to get there.
#[test]
fn the_next_stage_brings_back_everyone_with_their_own_keys() {
    for fallen in [&[1, 3][..], &[0, 1, 2, 3]] {
        let mut app = choose_mode(GameMode::Stage);
        join(&mut app, &[0, 1, 2, 3]);
        add_computers(&mut app, 0);
        fight(&mut app);
        let slots = [0, 1, 2, 3].map(|seat| slot_of_seat(&app, seat));
        app.step_one_tick();
        assert!(app.world.pool.exists[20]);
        // The only enemy changes sides, which ends the last phase.
        app.world.pool.slots[20].team = 1;
        for (seat, slot) in slots.into_iter().enumerate() {
            let fighter = &mut app.world.pool.slots[slot];
            if fallen.contains(&seat) {
                (fighter.hp, fighter.dark_hp, fighter.frame_id1) = (-7, 0, LYING);
            }
        }
        for _ in 0..300 {
            if app.world.stage_runtime.current_stage_id == 1 {
                break;
            }
            for slot in slots {
                let fighter = &mut app.world.pool.slots[slot];
                if fighter.hp > 0 {
                    fighter.x = app.world.bg_width;
                    fighter.x_position = f64::from(fighter.x);
                }
            }
            app.step_one_tick();
        }
        assert_eq!(app.world.stage_runtime.current_stage_id, 1, "{fallen:?}");
        assert!(slots
            .iter()
            .all(|&slot| app.world.pool.slots[slot].hp >= 100));

        for _ in 0..60 {
            app.step_one_tick();
        }
        for seat in 0..4 {
            for (action, facing) in [(CtrlAction::Left, 1), (CtrlAction::Right, 0)] {
                let before = slots.map(|slot| app.world.pool.slots[slot].x);
                let key = app.router.control_cfg.players[seat].keys[action as usize] as u8;
                app.send_vk_down(key);
                for _ in 0..6 {
                    app.step_one_tick();
                }
                app.send_vk_up(key);
                // Long enough to come to a stop.
                for _ in 0..10 {
                    app.step_one_tick();
                }
                let moved =
                    [0, 1, 2, 3].map(|other| app.world.pool.slots[slots[other]].x != before[other]);
                assert_eq!(moved, [0, 1, 2, 3].map(|other| other == seat), "{fallen:?}");
                assert_eq!(app.world.pool.slots[slots[seat]].facing, facing);
            }
        }
    }
}
