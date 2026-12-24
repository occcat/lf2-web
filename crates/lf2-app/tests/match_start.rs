//! Where the fighters go when a match starts.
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

use lf2_app::{CharSelectPhase, Lf2App, SceneId, VISIBLE_MODES};
use lf2_core::{CtrlAction, Edition, GameMode, VirtualKey, TYPE_CHARACTER};
use lf2_data::encrypt_dat;
use lf2_render::RenderCommand;
use lf2_testkit::synthetic::synthetic_vfs;

const DAVIS: u32 = 11;

fn app() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    // One enemy who never gets near the fighters.
    let stages: String = [0, 50]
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

/// Lets `humans` join, given by the number of the seat from 0, and confirms the characters.
fn join(app: &mut Lf2App, humans: &[usize]) {
    assert_eq!(app.router.scene, SceneId::CharSelect);
    for action in [CtrlAction::Attack, CtrlAction::Attack, CtrlAction::Jump] {
        for &seat in humans {
            press_action(app, seat, action);
        }
    }
}

/// Answers the question for the number of computers, which stage and survival mode do not ask.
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
}

/// Confirms "Fight!", the first of the match options.
fn fight(app: &mut Lf2App) {
    assert_eq!(app.router.char_select.phase, CharSelectPhase::MatchOptions);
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
/// A room seats its members first and its computers after them. It is the only way to get computer
/// allies in these modes, because the port's menu does not ask for them. The original's does.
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
            "slot 0 owner 0 team 1: Com, Com",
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

#[test]
fn stage_and_survival_mode() {
    let mut stage = choose_mode(GameMode::Stage);
    join(&mut stage, &[0, 2]);
    // Original: asks for the number of computers here, from none to one for every empty seat.
    fight(&mut stage);
    assert_eq!(stage.world.mode, GameMode::Stage);
    assert!(!stage.world.is_survival_stage);
    assert_eq!(
        lineup(&mut stage),
        [
            "slot 0 owner 0 team 1: 1P, P1",
            // Original: slot 2 owner 2, team 1 by default.
            "slot 1 owner 2 team 1: 3P, P3",
        ]
    );

    let mut survival = choose_mode(GameMode::Stage);
    join(&mut survival, &[1]);
    for key in [VirtualKey::Down, VirtualKey::Left, VirtualKey::Up] {
        press(&mut survival, key.as_u8());
    }
    fight(&mut survival);
    assert!(survival.world.is_survival_stage);
    // Original: slot 1 owner 1, team 1 by default.
    assert_eq!(lineup(&mut survival), ["slot 0 owner 1 team 2: 2P, P2"]);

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
    // "Fight!" is the last row.
    press(&mut app, VirtualKey::Up.as_u8());
    press_action(&mut app, 1, CtrlAction::Attack);
    assert_eq!(app.router.scene, SceneId::Battle);
    assert_eq!(app.world.mode, GameMode::Battle);
    // Original: the first four seats are team 1 by default, the others team 2.
    assert_eq!(
        lineup(&mut app),
        [
            // Original: slot 10 owner 10.
            "slot 0 owner 0 team 1: Com, Com",
            "slot 1 owner 1 team 2: 2P, P2",
            // Original: slot 12 owner 12.
            "slot 2 owner 2 team 1: Com, Com",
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
            // Original: the human takes the seat whose attack key accepts the match, so slot 0 owner 0
            // here, and the computer slot 11 owner 11. The team is 10 + the place in the bracket.
            "slot 0 owner 0 team 1: Com, Com",
            "slot 1 owner 1 team 2: 2P, P2",
        ]
    );
}
