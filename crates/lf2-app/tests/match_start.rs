//! Where the fighters go when a match starts, and what follows from it.
//!
//! The matches begin where players begin them: in the menu, or in an online room. Tests that set up
//! a world by hand choose the object slots themselves and cannot notice a change of these rules.
//!
//! As in the original, the human of seat N fights in object slot N, the computer of seat N in slot
//! N + 10, and `owner` (offset `0x354`) is that slot. See `0x00429730` for versus, stage, survival
//! and demo, `0x00438b40` for battle mode and `0x00432ab0` for the championship. The rest of the
//! original's code tells humans from computers by these numbers, which the later tests are about.
//!
//! The port still chooses some fighters and teams differently. Comments that start with "Original:"
//! say what the original does there.

use lf2_app::{
    compute_world_visible_opponents, CharSelectPhase, Lf2App, MatchOption, SceneId, SeatStep,
    VISIBLE_MODES,
};
use lf2_core::{CtrlAction, Edition, GameMode, VirtualKey, TYPE_CHARACTER};
use lf2_data::encrypt_dat;
use lf2_gameplay::WorldLuaBridge;
use lf2_lua::SimWorldBridge;
use lf2_render::{encode_bmp_24bpp_dims, format_hud_status, RenderCommand};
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
        fighter.x_position = f64::from(fighter.x);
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

fn slot_of_seat(app: &Lf2App, seat: usize) -> usize {
    let world = &app.world;
    world
        .starters()
        .find(|&slot| world.seat_in_slot(slot) == Some(seat))
        .unwrap()
}

/// Things released during a match bring a speed of 0.1 along. Those who start it do not.
#[test]
fn fighters_start_at_rest() {
    let app = versus(&[0, 1], 2);
    for slot in [0, 1, 12, 13] {
        assert!(app.world.pool.exists[slot], "{slot}");
        let fighter = &app.world.pool.slots[slot];
        let speed = (fighter.x_velocity, fighter.y_velocity, fighter.z_velocity);
        assert_eq!(speed, (0.0, 0.0, 0.0), "{slot}");
        let place = (fighter.x_position, fighter.z_position);
        assert_eq!(place, (fighter.x.into(), fighter.z.into()), "{slot}");
    }
}

#[test]
fn versus_mode() {
    assert_eq!(
        lineup(&mut versus(&[0], 1)),
        [
            "slot 0 owner 0 team 1: 1P, P1",
            "slot 11 owner 11 team 2: Com, Com",
        ]
    );
    // Seats without a player stay empty.
    assert_eq!(
        lineup(&mut versus(&[0, 2, 3], 0)),
        [
            "slot 0 owner 0 team 1: 1P, P1",
            "slot 2 owner 2 team 1: 3P, P3",
            "slot 3 owner 3 team 2: 4P, P4",
        ]
    );
    // Computers take the first empty seats, which can be in front of the humans.
    assert_eq!(
        lineup(&mut versus(&[2], 1)),
        [
            "slot 10 owner 10 team 2: Com, Com",
            "slot 2 owner 2 team 1: 3P, P3",
        ]
    );
    assert_eq!(
        lineup(&mut versus(&[1, 3], 3)),
        [
            "slot 10 owner 10 team 1: Com, Com",
            "slot 1 owner 1 team 2: 2P, P2",
            "slot 12 owner 12 team 1: Com, Com",
            "slot 3 owner 3 team 2: 4P, P4",
            "slot 14 owner 14 team 1: Com, Com",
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
            // These go by slot: first the humans, then the computers.
            for seat in [1, 2, 0, 3] {
                places[seat].0 = 50 + rng.next(0, 30);
            }
        }
        let fighters = [0, 1, 2, 3].map(|seat| &world.pool.slots[slot_of_seat(&app, seat)]);
        assert_eq!(fighters.map(|fighter| (fighter.x, fighter.z)), places);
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
            "slot 11 owner 11 team 1: Com, Com",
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
    assert_eq!(lineup(&mut survival), ["slot 1 owner 1 team 1: 2P, P2"]);

    for map in [0, 50] {
        let mut room = online_stage(map, 2, 2);
        assert_eq!(room.world.is_survival_stage, map == 50);
        assert_eq!(
            lineup(&mut room),
            [
                "slot 0 owner 0 team 1: 1P, P1",
                "slot 1 owner 1 team 1: 2P, P2",
                "slot 12 owner 12 team 1: Com, Com",
                "slot 13 owner 13 team 1: Com, Com",
            ]
        );
    }
}

/// The second player with one computer against another one.
fn armies() -> Lf2App {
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
    app
}

#[test]
fn battle_mode() {
    // The first four seats start in team 1, but the last computer cannot stay there with everyone.
    assert_eq!(
        lineup(&mut armies()),
        [
            "slot 10 owner 10 team 1: Com, Com",
            "slot 1 owner 1 team 1: 2P, P2",
            "slot 12 owner 12 team 2: Com, Com",
        ]
    );
}

#[test]
fn modes_that_choose_the_fighters_themselves() {
    // Two to eight computers, in teams drawn at random. Alone, a fighter's team is their slot.
    assert_eq!(
        lineup(&mut choose_mode(GameMode::Demo)),
        [
            "slot 10 owner 10 team 10: Com, Com",
            "slot 11 owner 11 team 11: Com, Com",
        ]
    );

    let mut championship = choose_mode(GameMode::OneOnOne);
    assert_eq!(championship.router.scene, SceneId::Tournament);
    // The row below the contestants starts the championship. Once the places are drawn, each further
    // press runs one match.
    press(&mut championship, VirtualKey::Up.as_u8());
    for _ in 0..16 {
        press_action(&mut championship, 0, CtrlAction::Attack);
        if championship.router.scene == SceneId::Battle {
            break;
        }
    }
    assert_eq!(
        lineup(&mut championship),
        [
            // The human keeps the first seat on either side of the bracket, see `championship.rs`.
            // Original: the team is 10 + the place in the bracket.
            "slot 0 owner 0 team 2: 1P, P1",
            "slot 11 owner 11 team 1: Com, Com",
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

/// Fusion (`0x004064d0`) is always started by a human, and is easy with a computer ally.
#[test]
fn a_human_fuses_with_a_standing_computer_ally_and_controls_firzen() {
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let fused = fuse(&mut app, [(firen, RUNNING, 600), (freeze, STANDING, 590)]);
    assert_eq!(fused, Some(firen));

    // The computer stays out of it, whether it runs alone or on the right of the human.
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let fused = fuse(&mut app, [(firen, STANDING, 590), (freeze, RUNNING, 600)]);
    assert_eq!(fused, None);
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let fused = fuse(&mut app, [(firen, RUNNING, 600), (freeze, RUNNING, 590)]);
    assert_eq!(fused, Some(firen));
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let fused = fuse(&mut app, [(firen, RUNNING, 590), (freeze, RUNNING, 600)]);
    assert_eq!(fused, Some(firen));
}

/// F7 in stage mode (`0x0041bc90`) heals the slots below 8 in team 1.
#[test]
fn f7_in_stage_mode_does_not_heal_computer_allies() {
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
    assert_eq!(app.world.pool.slots[computer].hp, 100);
}

/// In stage mode, computer allies wait for the leading human (`0x004094b0`, the slots below 10).
#[test]
fn computer_allies_do_not_follow_each_other() {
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
    // The other computer is not a human, however far ahead it is.
    assert!(!runs_on(true));
}

/// Damage and kills are counted in the slot that `owner` names (`0x0042e100`).
#[test]
fn the_score_goes_to_the_attacker_even_after_an_empty_seat() {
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
    assert_eq!(slots[attacker].total_attack, 30);
    assert_eq!(slots[bystander].total_attack, 0);
}

/// A frame number that no fighter has must not remove one who is alive, whoever controls it.
#[test]
fn nobody_vanishes_from_a_frame_out_of_range() {
    let mut app = versus(&[2], 2);
    let slots: Vec<usize> = app.world.starters().collect();
    assert_eq!(slots, [2, 10, 11]);
    for &slot in &slots {
        app.world.pool.slots[slot].frame_id1 = 450;
    }
    app.step_one_tick();
    assert_eq!(app.world.starters().collect::<Vec<_>>(), slots);
}

/// The buttons and the side bar of the page, for a match without the first player.
#[test]
fn the_page_reaches_everyone_and_makes_only_a_human_attack() {
    let mut app = versus(&[2], 1);
    let [human, computer] = [2, 0].map(|seat| slot_of_seat(&app, seat));

    let state: serde_json::Value = serde_json::from_str(&app.build_state_json()).unwrap();
    let listed = state["fighters"].as_array().unwrap().iter();
    let slots: Vec<_> = listed.map(|f| f["slot"].as_u64().unwrap()).collect();
    assert_eq!(slots, [human as u64, computer as u64]);
    assert_eq!(state["humanPlayers"][0]["slot"], human);
    assert_eq!(
        state["humanPlayers"][0]["charId"],
        state["fighters"][0]["id"]
    );

    for slot in [human, computer] {
        app.world.pool.slots[slot].hp = 100;
    }
    app.refill_mp();
    assert_eq!(app.world.pool.slots[human].hp, 500);
    assert_eq!(app.world.pool.slots[computer].hp, 500);

    assert_eq!(app.trigger_p1_frame(PUNCH as i32, -1), 1);
    assert_eq!(app.world.pool.slots[human].frame_id1, PUNCH);
    assert_eq!(app.world.pool.slots[computer].frame_id1, STANDING);

    // Nobody is there to attack in a demo.
    let mut demo = choose_mode(GameMode::Demo);
    assert_eq!(demo.trigger_p1_frame(PUNCH as i32, -1), 0);
}

#[test]
fn the_health_bar_floats_over_the_opponent_of_the_first_human() {
    let app = versus(&[3], 1);
    let [human, computer] = [3, 0].map(|seat| slot_of_seat(&app, seat));
    let teams = [human, computer].map(|slot| app.world.pool.slots[slot].team);
    assert_eq!(teams, [2, 1]);
    let opponents = compute_world_visible_opponents(&app.world, app.db.as_ref().unwrap(), None);
    let slots: Vec<usize> = opponents.iter().map(|o| o.slot).collect();
    assert_eq!(slots, [computer]);
}

/// Scripts create their objects from slot 10 on, where the computers are.
#[test]
fn scripts_work_around_the_slots_of_the_fighters() {
    let (mut app, firen, freeze) = firen_and_computer_freeze();
    let enemy = slot_of_seat(&app, 1);
    assert!(fuse(&mut app, [(firen, RUNNING, 600), (freeze, STANDING, 590)]).is_some());
    assert!(!app.world.pool.exists[freeze]);
    // The slot is empty now, but Freeze returns to it when the fusion ends.
    let db = app.db.as_ref().unwrap();
    let mut bridge = WorldLuaBridge::new(&mut app.world, db);
    let created = [0; 3].map(|_| {
        let slot = bridge.spawn_projectile(firen as u16, "200", 700.0, 0.0, 400.0, 0.0, 0.0);
        usize::from(slot.unwrap())
    });
    assert_eq!((enemy, freeze), (11, 12));
    assert_eq!(created, [10, 13, 14]);

    // Hit sparks need some object to carry them. Without the first player, slot 0 is empty.
    let mut app = versus(&[2], 1);
    let db = app.db.as_ref().unwrap();
    WorldLuaBridge::new(&mut app.world, db).spawn_effect("spark", 300.0, 0.0, 400.0);
    let sparks = app
        .world
        .starters()
        .map(|slot| app.world.pool.slots[slot].spark_count);
    assert_eq!(sparks.sum::<usize>(), 1);
}

/// Leaves only the fighters of one team alive.
fn decide(app: &mut Lf2App) {
    let fighters: Vec<usize> = app.world.starters().collect();
    let pool = &mut app.world.pool;
    let winner = pool.slots[fighters[0]].team;
    for slot in fighters {
        if pool.slots[slot].team != winner {
            pool.slots[slot].hp = 0;
        }
    }
}

/// Runs until the score board accepts a key.
fn wait_for_the_score_board(app: &mut Lf2App) {
    decide(app);
    for _ in 0..144 {
        app.step_one_tick();
    }
    assert_eq!(app.world.round_counter, 144);
    assert_eq!(app.router.scene, SceneId::Battle);
}

/// The main loop (`0x0041bc90`) lets the counter of a demo run on to 350, and the character menu
/// (`0x00429730`) then draws another one.
#[test]
fn demos_follow_each_other() {
    let mut app = choose_mode(GameMode::Demo);
    let mut lineups = Vec::new();
    for _ in 0..12 {
        let world = &app.world;
        assert_eq!(app.router.scene, SceneId::Battle);
        assert_eq!((world.mode, world.tick_count), (GameMode::Demo, 0));
        let fighters: Vec<usize> = world.starters().collect();
        assert!((2..=8).contains(&fighters.len()));
        for &slot in &fighters {
            let fighter = &world.pool.slots[slot];
            assert!(slot >= 10, "a computer in the slot of a human");
            assert_eq!((fighter.hp, fighter.mp, fighter.blink_time), (500, 200, 75));
        }
        let start = |slot: usize| {
            let fighter = &world.pool.slots[slot];
            (slot, fighter.file_idx, fighter.team, fighter.x, fighter.z)
        };
        lineups.push(fighters.into_iter().map(start).collect::<Vec<_>>());

        // Whatever the winners do meanwhile, they do not press the keys of a player.
        decide(&mut app);
        for tick in 1..350 {
            app.step_one_tick();
            assert_eq!(app.world.round_counter, tick);
        }
        app.world.fast_forward = true;
        app.step_one_tick();
        assert!(app.world.fast_forward, "F5 applies to all demos");
    }
    let count = lineups.len();
    lineups.sort();
    lineups.dedup();
    assert_eq!(lineups.len(), count);
}

/// The match is over, and the key that ended it does nothing else, however long it is held.
fn assert_left_for(app: &mut Lf2App, menu: SceneId) {
    assert_eq!(app.router.scene, menu);
    let step = app.router.char_select.phase;
    for _ in 0..10 {
        app.step_one_tick();
    }
    assert_eq!(app.router.scene, menu);
    assert_eq!(app.router.char_select.phase, step);
}

#[test]
fn any_player_can_leave_a_demo() {
    for seat in 0..4 {
        for action in [CtrlAction::Attack, CtrlAction::Jump] {
            let mut app = choose_mode(GameMode::Demo);
            let vk = app.router.control_cfg.players[seat].keys[action as usize] as u8;
            // As in the original, only F4 works during the fight.
            press(&mut app, vk);
            wait_for_the_score_board(&mut app);
            app.send_vk_down(vk);
            app.step_one_tick();
            assert_left_for(&mut app, SceneId::ModeSelect);
            // Pressed again, the keys of the first player work as usual.
            if seat == 0 && action == CtrlAction::Attack {
                app.send_vk_up(vk);
                press(&mut app, vk);
                assert_ne!(app.router.scene, SceneId::ModeSelect);
            }
        }
    }
    // The other keys do nothing.
    let mut app = choose_mode(GameMode::Demo);
    wait_for_the_score_board(&mut app);
    press_action(&mut app, 0, CtrlAction::Defend);
    assert_eq!(app.router.scene, SceneId::Battle);

    for (pause, decided) in [(false, false), (true, false), (false, true)] {
        let mut app = choose_mode(GameMode::Demo);
        if decided {
            wait_for_the_score_board(&mut app);
        }
        if pause {
            press(&mut app, VirtualKey::F1.as_u8());
            for _ in 0..3 {
                app.step_one_tick();
            }
            assert!(app.world.battle_paused);
        }
        press(&mut app, VirtualKey::F4.as_u8());
        app.step_one_tick();
        assert_left_for(&mut app, SceneId::ModeSelect);
    }
}

/// While the main loop (`0x0041bc90`) is paused, it draws nothing over the fight but "PAUSE" and
/// the mode. This also goes for the score board, during which a match can still be paused.
#[test]
fn a_pause_hides_everything_else_over_the_fight() {
    const LETTERS: &str = "data/ui/MENU_CLIP3.bmp";
    const SIGNS: [&str; 4] = ["PAUSE.bmp", "DEMO.bmp", "SCORE_BOARD1.bmp", LETTERS];
    /// All signs and texts, in the order in which they are drawn. Other pictures have no name.
    fn picture(app: &mut Lf2App) -> Vec<String> {
        app.render();
        let signs = SIGNS.map(|name| app.renderer.get_texture(&app.vfs, name));
        let commands = app.renderer.commands().iter();
        let names = commands.map(|c| match c {
            RenderCommand::BlitSprite { texture, .. } => signs
                .iter()
                .position(|sign| *sign == Some(*texture))
                .map_or("<other>", |sign| SIGNS[sign]),
            RenderCommand::DrawText { text, .. } | RenderCommand::DrawTextOpaque { text, .. } => {
                text
            }
            _ => "<other>",
        });
        names.map(str::to_string).collect()
    }
    let demo = || choose_mode(GameMode::Demo);
    let locked = || {
        let mut app = versus(&[0], 1);
        press(&mut app, VirtualKey::F3.as_u8());
        app.step_one_tick();
        app
    };
    let stage = || {
        let mut app = choose_mode(GameMode::Stage);
        join(&mut app, &[0]);
        add_computers(&mut app, 0);
        fight(&mut app);
        app.step_one_tick();
        app
    };
    let decided = || {
        let mut app = versus(&[0], 1);
        app.world.round_counter = 150;
        app
    };
    let in_battle = || {
        let mut app = armies();
        app.step_one_tick();
        app
    };
    let demo_signs = [
        "Press F4 or 'Attack' to exit",
        "http://www.LittleFighter.com",
        "DEMO.bmp",
    ];
    let matches: [(&dyn Fn() -> Lf2App, &[&str]); 5] = [
        (&demo, &demo_signs),
        (&locked, &["Function Keys Locked"]),
        (&stage, &[LETTERS]),
        (&decided, &["SCORE_BOARD1.bmp"]),
        (&in_battle, &["Man: "]),
    ];
    for (start, usual) in matches {
        let mut app = start();
        for name in SIGNS {
            let dot = encode_bmp_24bpp_dims(1, 1, &[255; 4]).unwrap();
            app.vfs.write_file(name, dot);
        }
        for paused in [false, true, false] {
            let picture = picture(&mut app);
            let sign = picture.iter().position(|name| name == "PAUSE.bmp");
            if paused {
                // Its letters come one by one, three times for the outline and once in color.
                let (mode, ..) = format_hud_status(
                    app.world.mode as i32,
                    app.world.stage_runtime.current_stage_id as i32,
                    app.world.difficulty,
                    false,
                );
                assert_eq!(picture[sign.unwrap() + 1..].concat(), mode.repeat(4));
            } else {
                assert_eq!(sign, None);
                for name in usual {
                    assert!(
                        picture.iter().any(|shown| shown.starts_with(name)),
                        "{name}"
                    );
                }
            }
            press(&mut app, VirtualKey::F1.as_u8());
            for _ in 0..3 {
                app.step_one_tick();
            }
        }
    }
}

/// The original reads the keys of the first eight slots there, and no computer is in one of them.
#[test]
fn the_score_board_waits_for_a_player_and_not_for_a_computer() {
    let mut app = versus(&[0], 1);
    let [human, computer] = [0, 1].map(|seat| slot_of_seat(&app, seat));
    app.world.pool.slots[human].hp = 0;
    for _ in 0..1000 {
        app.step_one_tick();
        app.world.pool.slots[computer].click_attack = true;
    }
    assert_eq!(app.router.scene, SceneId::Battle);
    app.send_vk_down(app.router.control_cfg.players[0].keys[CtrlAction::Attack as usize] as u8);
    app.step_one_tick();
    app.step_one_tick();
    assert_left_for(&mut app, SceneId::CharSelect);

    // So can those who only watch. Their other keys have something else to say, see
    // `a_decided_versus_match_can_go_on`.
    for seat in [1, 2, 3] {
        let mut app = versus(&[0], 1);
        press_action(&mut app, seat, CtrlAction::Attack);
        wait_for_the_score_board(&mut app);
        press_action(&mut app, seat, CtrlAction::Up);
        assert_eq!(app.router.scene, SceneId::Battle);
        press_action(&mut app, seat, CtrlAction::Attack);
        app.step_one_tick();
        assert_left_for(&mut app, SceneId::CharSelect);
    }

    // A player whose fighter is gone, for instance in a fusion, can close it too. The keys they held
    // at that moment do not.
    let mut app = versus(&[0, 1], 0);
    let gone = slot_of_seat(&app, 1);
    app.world.pool.slots[gone].click_attack = true;
    app.world.pool.exists[gone] = false;
    for _ in 0..300 {
        app.step_one_tick();
    }
    assert_eq!(app.router.scene, SceneId::Battle);
    press_action(&mut app, 1, CtrlAction::Attack);
    app.step_one_tick();
    assert_left_for(&mut app, SceneId::CharSelect);
}

/// What a fighter of a seat has: health, the most of it, mana, and the health lost so far.
fn condition(app: &Lf2App, seat: usize) -> (i32, i32, i32, i32) {
    let fighter = &app.world.pool.slots[slot_of_seat(app, seat)];
    (
        fighter.hp,
        fighter.max_hp,
        fighter.mp,
        fighter.hp_lost as i32,
    )
}

fn places(app: &Lf2App) -> Vec<(i32, i32)> {
    let fighters = app.world.starters().map(|slot| &app.world.pool.slots[slot]);
    fighters.map(|fighter| (fighter.x, fighter.z)).collect()
}

/// The score board of a versus match offers more than the original: Jump brings everybody back
/// where they are, Defend starts over on the same ground.
#[test]
fn a_decided_versus_match_can_go_on() {
    let mut app = versus(&[0, 1], 1);
    app.router.char_select.start_hp = 500;
    let loser = slot_of_seat(&app, 1);
    for _ in 0..40 {
        app.step_one_tick();
    }
    app.world.pool.slots[loser].hp_lost = 77;
    wait_for_the_score_board(&mut app);
    assert!(app.world.pool.slots[loser].hp <= 0);
    let before = places(&app);

    // Jump: on with the same match. Even the one who fell may ask for it.
    press_action(&mut app, 1, CtrlAction::Jump);
    assert_eq!(
        (app.router.scene, app.world.round_counter),
        (SceneId::Battle, 0)
    );
    assert_eq!(condition(&app, 1), (500, 500, 500, 77), "the score goes on");
    assert_eq!(condition(&app, 0).0, 500);
    assert_eq!(places(&app), before, "where they were");
    // The fallen get up, and nobody has won by then.
    for _ in 0..120 {
        app.step_one_tick();
    }
    let risen = &app.world.pool.slots[loser];
    assert!(risen.hp > 0 && risen.y == 0);
    assert_eq!(app.world.round_counter, 0);
    assert_eq!(app.world.winning_team, -1);

    // Defend: another round. Nothing lies around, everybody stands somewhere else, the score
    // starts anew.
    let stray = (20..app.world.pool.exists.len())
        .find(|&slot| !app.world.pool.exists[slot])
        .unwrap();
    app.world.pool.exists[stray] = true;
    app.world.pool.slots[loser].mp = 3;
    wait_for_the_score_board(&mut app);
    let before = places(&app);
    press_action(&mut app, 0, CtrlAction::Defend);
    assert_eq!(
        (app.router.scene, app.world.round_counter),
        (SceneId::Battle, 0)
    );
    for seat in [0, 1] {
        assert_eq!(condition(&app, seat), (500, 500, 500, 0));
    }
    assert!(!app.world.pool.exists[stray]);
    assert_eq!(app.world.starters().count(), 3);
    assert_ne!(places(&app), before);
    let fighters: Vec<_> = app.world.starters().collect();
    let fighters = fighters.iter().map(|&slot| &app.world.pool.slots[slot]);
    assert!(fighters
        .clone()
        .all(|fighter| fighter.frame_id1 == 0 && fighter.y == 0 && fighter.blink_time > 0));

    // A key that is still held from the fight chooses nothing, a new press does.
    let defend = app.router.control_cfg.players[0].keys[CtrlAction::Defend as usize] as u8;
    for _ in 0..40 {
        app.step_one_tick();
    }
    app.send_vk_down(defend);
    wait_for_the_score_board(&mut app);
    for _ in 0..30 {
        app.step_one_tick();
    }
    assert_eq!(app.world.round_counter, 144, "still asking");
    app.send_vk_up(defend);
    app.step_one_tick();
    press(&mut app, defend);
    assert_eq!(app.world.round_counter, 0);

    // Whoever wants to leave comes first when two press in the same tick.
    for _ in 0..40 {
        app.step_one_tick();
    }
    wait_for_the_score_board(&mut app);
    let key = |seat: usize, action: CtrlAction| {
        app.router.control_cfg.players[seat].keys[action as usize] as u8
    };
    let (jump, attack) = (key(0, CtrlAction::Jump), key(1, CtrlAction::Attack));
    app.send_vk_down(jump);
    app.send_vk_down(attack);
    app.step_one_tick();
    app.send_vk_up(jump);
    app.send_vk_up(attack);
    app.step_one_tick();
    assert_left_for(&mut app, SceneId::CharSelect);
}

/// In a room the host has the say, who sits in the first seat. If the host says nothing, the
/// match ends after a while.
#[test]
fn the_host_of_a_room_decides_what_follows_a_versus_match() {
    const ATTACK: u32 = 0x08;
    const JUMP: u32 = 0x04;
    const DEFEND: u32 = 0x02;
    let seats: [u32; 8] = std::array::from_fn(|seat| match seat {
        0 | 1 => DAVIS | (seat as u32 + 1) << 16,
        _ => 0,
    });
    let mut app = app();
    assert!(app.online_begin(0, 99, 1, 7, 0, seats));
    let mut frame = 0;
    let mut step = |app: &mut Lf2App, actions: [u32; 4]| {
        frame += 1;
        app.online_step(frame, actions)
    };
    // The second player falls. The board comes up and waits.
    let fall = |app: &mut Lf2App| {
        let loser = slot_of_seat(app, 1);
        app.world.pool.slots[loser].hp = 0;
    };
    let wait = |app: &mut Lf2App, step: &mut dyn FnMut(&mut Lf2App, [u32; 4]) -> i32| {
        while app.world.round_counter < 144 {
            assert_eq!(step(app, [0; 4]), 1);
        }
    };
    fall(&mut app);
    wait(&mut app, &mut step);

    // The guest has no say in it.
    for keys in [ATTACK, JUMP, DEFEND] {
        assert_eq!(step(&mut app, [0, keys, 0, 0]), 1);
        assert_eq!(step(&mut app, [0; 4]), 1);
        assert_eq!(app.world.round_counter, 144);
    }
    // The host lets it go on, twice.
    assert_eq!(step(&mut app, [JUMP, 0, 0, 0]), 1);
    assert_eq!(app.world.round_counter, 0);
    assert_eq!(condition(&app, 1).0, 500);
    for _ in 0..40 {
        assert_eq!(step(&mut app, [0; 4]), 1);
    }
    fall(&mut app);
    wait(&mut app, &mut step);
    assert_eq!(step(&mut app, [DEFEND, 0, 0, 0]), 1);
    assert_eq!((app.world.round_counter, app.online.result), (0, 0));

    // The host is away: the match ends by itself, with the team that won.
    for _ in 0..40 {
        assert_eq!(step(&mut app, [0; 4]), 1);
    }
    fall(&mut app);
    wait(&mut app, &mut step);
    let mut waited = 0;
    while step(&mut app, [0; 4]) == 1 {
        waited += 1;
        assert!(waited < 2000, "the board waits for ever");
    }
    assert_eq!(waited + 1, lf2_app::online::ROOM_BOARD_WAIT - 1);
    assert_eq!(app.online.result, 1, "the team of the host");
    app.online_end();

    // And the host can end it at once.
    assert!(app.online_begin(0, 99, 1, 7, 0, seats));
    let mut frame = 0;
    let mut step = |app: &mut Lf2App, actions: [u32; 4]| {
        frame += 1;
        app.online_step(frame, actions)
    };
    fall(&mut app);
    wait(&mut app, &mut step);
    assert_eq!(step(&mut app, [ATTACK, 0, 0, 0]), 2);
    assert_eq!(app.online.result, 1);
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

/// Walks to the row for the health, which only a versus match has, and presses it `times` times.
fn choose_health(app: &mut Lf2App, times: usize) {
    assert_eq!(app.router.char_select.phase, CharSelectPhase::MatchOptions);
    while app.router.char_select.option != MatchOption::Hp {
        press(app, VirtualKey::Down.as_u8());
    }
    for _ in 0..times {
        press(app, VirtualKey::Return.as_u8());
    }
}

fn health_of_everyone(app: &Lf2App) -> Vec<(i32, i32, i32, i32)> {
    let starters = app.world.starters();
    let fighters = starters.map(|slot| &app.world.pool.slots[slot]);
    fighters
        .map(|f| (f.hp, f.dark_hp, f.max_hp, f.mp))
        .collect()
}

#[test]
fn a_versus_match_starts_with_the_health_that_was_chosen() {
    let mut app = choose_mode(GameMode::Vs);
    join(&mut app, &[0, 1]);
    add_computers(&mut app, 1);
    let scene = &app.router.char_select;
    assert_eq!((scene.option_rows().len(), scene.start_hp), (7, 500));

    // The row stands between the difficulty and the exit, and the rows go round.
    while app.router.char_select.option != MatchOption::Difficulty {
        press(&mut app, VirtualKey::Down.as_u8());
    }
    press(&mut app, VirtualKey::Down.as_u8());
    assert_eq!(app.router.char_select.option, MatchOption::Hp);
    press(&mut app, VirtualKey::Down.as_u8());
    assert_eq!(app.router.char_select.option, MatchOption::Exit);
    press(&mut app, VirtualKey::Down.as_u8());
    assert_eq!(app.router.char_select.option, MatchOption::Fight);
    for _ in 0..2 {
        press(&mut app, VirtualKey::Up.as_u8());
    }
    assert_eq!(app.router.char_select.option, MatchOption::Hp);
    for health in [1000, 2000, 5000, 500, 1000, 2000] {
        press(&mut app, VirtualKey::Return.as_u8());
        assert_eq!(app.router.char_select.start_hp, health);
    }
    assert_eq!(app.router.char_select.phase, CharSelectPhase::MatchOptions);

    fight(&mut app);
    assert_eq!(health_of_everyone(&app), [(2000, 2000, 2000, 200); 3]);

    // The mana comes back by the share of the health that is gone: half of it here, as at 250
    // of 500. Nobody presses a key, so nobody spends any.
    let [hurt, whole] = [0, 1].map(|seat| slot_of_seat(&app, seat));
    let computer = app
        .world
        .starters()
        .find(|slot| ![hurt, whole].contains(slot));
    app.world.pool.exists[computer.unwrap()] = false;
    app.world.pool.slots[hurt].hp = 1000;
    let mana = |app: &Lf2App| [hurt, whole].map(|slot| app.world.pool.slots[slot].mp);
    let before = mana(&app);
    while mana(&app) == before {
        app.step_one_tick();
    }
    assert_eq!(mana(&app), [before[0] + 3, before[1] + 1]);

    // Whatever heals, heals up to what the fighter started with.
    app.refill_mp();
    assert_eq!(app.world.pool.slots[hurt].hp, 2000);
    app.world.pool.slots[hurt].hp = 100;
    app.send_vk_down(VirtualKey::F7.as_u8());
    app.send_vk_up(VirtualKey::F7.as_u8());
    for _ in 0..2 {
        app.step_one_tick();
    }
    let healed = &app.world.pool.slots[hurt];
    assert_eq!((healed.hp, healed.dark_hp, healed.mp), (2000, 2000, 500));
}

#[test]
fn only_a_versus_match_asks_for_the_health() {
    let mut app = choose_mode(GameMode::Vs);
    join(&mut app, &[0]);
    add_computers(&mut app, 1);
    choose_health(&mut app, 3);
    assert_eq!(app.router.char_select.start_hp, 5000);
    app.router.change_scene(SceneId::ModeSelect, None);

    // A stage keeps to the six rows of the original and to its 500.
    let mut app = {
        let health = app.router.char_select.start_hp;
        let mut stage = choose_mode(GameMode::Stage);
        stage.router.char_select.start_hp = health;
        stage.router.char_select.option = MatchOption::Hp;
        stage
    };
    join(&mut app, &[0]);
    add_computers(&mut app, 1);
    assert_eq!(app.router.char_select.option_rows().len(), 6);
    let mut seen = Vec::new();
    for _ in 0..6 {
        press(&mut app, VirtualKey::Down.as_u8());
        seen.push(app.router.char_select.option);
    }
    assert!(!seen.contains(&MatchOption::Hp), "{seen:?}");
    fight(&mut app);
    assert_eq!(health_of_everyone(&app), [(500, 500, 500, 500); 2]);
}

#[test]
fn a_room_names_the_health_of_its_versus_matches() {
    // Two players, each in a team.
    let seats: [u32; 8] = std::array::from_fn(|seat| match seat {
        0 | 1 => DAVIS | (seat as u32 + 1) << 16,
        _ => 0,
    });
    let mut app = app();
    app.router.char_select.start_hp = 2000;
    assert!(!app.set_online_start_hp(700), "not one of the choices");
    assert!(app.set_online_start_hp(1000));
    assert!(app.online_begin(0, 99, 1, 7, 0, seats));
    assert_eq!(health_of_everyone(&app), [(1000, 1000, 1000, 200); 2]);
    app.online_end();
    assert_eq!(
        app.router.char_select.start_hp, 2000,
        "what the player chose"
    );

    // It counts for one match. Without it the fighters start as in the original.
    assert!(app.online_begin(0, 99, 1, 7, 0, seats));
    assert_eq!(health_of_everyone(&app), [(500, 500, 500, 200); 2]);
    app.online_end();

    // A stage of a room does not look at it.
    assert!(app.set_online_start_hp(5000));
    let together = seats.map(|seat| if seat == 0 { 0 } else { DAVIS | 1 << 16 });
    assert!(app.online_begin(1, 0, 1, 7, 0, together));
    assert_eq!(health_of_everyone(&app), [(500, 500, 500, 500); 2]);
    app.online_end();
    assert_eq!(app.router.char_select.start_hp, 2000);
}
