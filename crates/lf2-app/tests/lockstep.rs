//! An online room runs the same match on every client, one tick at a time.

use lf2_app::Lf2App;
use lf2_core::{Edition, VirtualKey};
use lf2_data::encrypt_dat;
use lf2_testkit::synthetic::synthetic_vfs;

const FIREN: u32 = 7;
const FREEZE: u32 = 8;
const DAVIS: u32 = 11;
const COMPUTER: u32 = 1 << 24;

fn app() -> Lf2App {
    let mut app = Lf2App::new(Edition::Vanilla, true);
    app.vfs = synthetic_vfs();
    let stages: String = [0, 50]
        .map(|id| {
            format!("<stage> id: {id}\n<phase> bound: 1200\n  id: 5 hp: 100 times: 3 ratio: 1\n<phase_end>\n<stage_end>\n")
        })
        .concat();
    app.vfs
        .write_file("data/stage.dat", encrypt_dat(stages.as_bytes()));
    assert!(app.load_edition_internal(Edition::Vanilla, false) > 0);
    app
}

/// Plays on, with keys that move the first player about and make them fight.
fn play_locally(app: &mut Lf2App, ticks: usize) {
    for tick in 0..ticks {
        for (key, period) in [(b'D', 40), (b'J', 6), (b'K', 14), (b'L', 22)] {
            if tick % period < period / 2 {
                app.send_vk_down(key);
            } else {
                app.send_vk_up(key);
            }
        }
        app.step_one_tick();
    }
    assert!(app.in_battle());
}

/// The buttons of a player at a tick. Both clients receive the same ones.
fn buttons(player: u32, tick: u32) -> u32 {
    let held = (tick / 8 + 3 * player).wrapping_mul(0x9E37_79B1) >> 25;
    held << 1
}

/// Runs a match on both clients and compares them before it starts and after every tick.
fn assert_in_step(clients: &mut [Lf2App; 2], mode: i32, map: i32, slots: [u32; 8]) {
    for (seat, app) in clients.iter_mut().enumerate() {
        assert!(app.online_begin(mode, map, 1, 0xF00D, seat as i32, slots));
    }
    for tick in 0..=600 {
        if tick > 0 {
            let actions = [buttons(0, tick), buttons(1, tick), 0, 0];
            let [a, b] = clients.each_mut().map(|app| app.online_step(tick, actions));
            assert_eq!(a, b, "mode {mode}, tick {tick}");
            if a != 1 {
                break;
            }
        }
        let [a, b] = clients.each_ref().map(|app| {
            let world = &app.world;
            (world.tick_count, world.state_hash64(), app.online_hash())
        });
        assert_eq!(a, b, "mode {mode}, tick {tick}");
    }
    assert!(clients[0].world.tick_count > 100);
}

/// Neither client may bring anything along that the other one does not have.
#[test]
fn a_match_is_the_same_whatever_the_players_did_before() {
    let mut clients = [app(), app()];
    let [versus, stage] = &mut clients;
    versus.quick_vs(FIREN as i32, FREEZE as i32, 0);
    play_locally(versus, 300);
    stage.quick_stage(DAVIS as i32, 100);
    stage.send_vk_down(VirtualKey::F8.as_u8());
    play_locally(stage, 500);
    // One goes back to the menu, the other one joins right out of the match.
    versus.return_to_menu();

    let team = |character: u32, team: u32| character | team << 16;
    let versus = [
        team(DAVIS, 1),
        team(FREEZE, 2),
        team(FIREN, 1) | COMPUTER,
        0,
        team(DAVIS, 2) | COMPUTER,
        0,
        0,
        0,
    ];
    let allies = [
        team(DAVIS, 1),
        team(FREEZE, 1),
        team(FIREN, 1) | COMPUTER,
        0,
        0,
        0,
        0,
        0,
    ];
    // Each match is also what the next one must not notice, but that is the same on both sides.
    for (mode, map, slots) in [(0, 0, versus), (1, 0, allies), (2, 50, allies)] {
        assert_in_step(&mut clients, mode, map, slots);
    }
}
