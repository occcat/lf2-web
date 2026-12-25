//! An enemy without HP must not hang the stage from where no player can walk (`OUT_OF_REACH_TICKS`).

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, Object, WorldState, OUT_OF_REACH_TICKS};
use lf2_testkit::dist::DistDir;

const WIDTH: i32 = 2400;
const ENEMY: usize = 20;
/// Frames that go on for good, with and without a body.
const MOVE: u32 = 300;
const SCENE: u32 = 329;
const JOINING: u32 = 219;
/// The body is up to the left of the picture, as Kate hides it.
const HIDDEN: u32 = 328;
/// In the real stages, the last enemy has gone soon after the limit.
const SOON_AFTER: u32 = OUT_OF_REACH_TICKS as u32 + 30;
/// The dragon hides between its attacks, which does not count.
const LONG: u32 = 2 * OUT_OF_REACH_TICKS as u32;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let mut fighter = String::from("<bmp_begin>\nname: Fighter\n<bmp_end>\n");
    for (frame, state) in [(0, 0), (JOINING, 15), (MOVE, 3), (SCENE, 3), (HIDDEN, 3)] {
        let body = match frame {
            SCENE => "",
            HIDDEN => "bdy: kind: 0 x: -210 y: -150 w: 43 h: 62 bdy_end:",
            _ => "bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:",
        };
        fighter.push_str(&format!(
            "<frame> {frame} pose pic: 0 state: {state} wait: 3 next: {frame} \
             centerx: 40 centery: 79 {body} <frame_end>\n"
        ));
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn stand_at(object: &mut Object, x: i32) {
    (object.x, object.x_position) = (x, f64::from(x));
}

/// A player and an enemy at `x` who came on with 0 HP and never ends its move. `setup` changes that.
fn stage_with(db: &AssetDb, x: i32, setup: impl FnOnce(&mut Object)) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, 1, 1, 400, 420, true));
    put_enemy(&mut world, db, ENEMY, x, setup);
    world
}

fn put_enemy(
    world: &mut WorldState,
    db: &AssetDb,
    slot: usize,
    x: i32,
    setup: impl FnOnce(&mut Object),
) {
    let enemy = &mut world.pool.slots[slot];
    enemy.reset();
    enemy.file_idx = db.file_idx_by_id(1).expect("known id");
    (enemy.team, enemy.owner, enemy.frame_id1) = (5, slot as i32, MOVE);
    (enemy.hp, enemy.max_hp) = (0, 0);
    (enemy.z, enemy.z_position) = (420, 420.0);
    stand_at(enemy, x);
    setup(enemy);
    world.pool.exists[slot] = true;
}

fn run(world: &mut WorldState, db: &AssetDb, ticks: u16) {
    for _ in 0..ticks {
        world.step_frame(db, &FrameInput::default());
    }
}

#[test]
fn an_enemy_beyond_either_edge_is_gone_in_the_end() {
    let db = synthetic_db();
    // The bound of the phase, or without one the edge of the background.
    for (x, bound) in [(-1, 0), (WIDTH + 1, 0), (1201, 1200), (WIDTH + 1, 6000)] {
        let mut world = stage_with(&db, x, |_| ());
        world.stage_player_x_bound = bound;
        run(&mut world, &db, OUT_OF_REACH_TICKS - 1);
        assert!(world.pool.exists[ENEMY], "{x} {bound}");
        run(&mut world, &db, 1);
        assert!(
            !world.pool.exists[ENEMY],
            "{x} {bound}: the stage can go on"
        );
    }
}

/// Like an enemy that lies.
#[test]
fn an_enemy_that_was_to_join_joins_and_another_life_is_used() {
    let db = synthetic_db();
    let mut world = stage_with(&db, -60, |enemy| {
        (enemy.join_hp, enemy.join_reserve) = (80, 2);
        (enemy.y, enemy.y_position) = (-50, -50.0);
    });
    run(&mut world, &db, OUT_OF_REACH_TICKS);
    let ally = &world.pool.slots[ENEMY];
    assert_eq!((ally.team, ally.hp, ally.reserve), (1, 80, 2));
    assert_eq!((ally.y, ally.frame_id1), (0, JOINING));

    let mut world = stage_with(&db, -60, |enemy| (enemy.max_hp, enemy.reserve) = (500, 2));
    run(&mut world, &db, OUT_OF_REACH_TICKS);
    let enemy = &world.pool.slots[ENEMY];
    assert_eq!((enemy.team, enemy.hp, enemy.reserve), (5, 500, 1));
}

#[test]
fn only_an_enemy_without_hp_beyond_the_reach_of_the_players_is_counted() {
    let db = synthetic_db();
    type Setup = fn(&mut Object);
    let cases: [(&str, i32, Setup); 7] = [
        ("at the left edge", 0, |_| ()),
        ("at the bound", 1200, |_| ()),
        ("alive", 1300, |o| (o.hp, o.max_hp) = (1, 500)),
        ("an ally", -60, |o| o.team = 1),
        ("the timer of a scene", 1300, |o| o.frame_id1 = SCENE),
        ("a hidden actor", 1300, |o| o.frame_id1 = HIDDEN),
        ("on nobody's side", 1300, |o| o.team = 0),
    ];
    for (who, x, setup) in cases {
        let mut world = stage_with(&db, x, setup);
        world.stage_player_x_bound = 1200;
        run(&mut world, &db, 3);
        assert_eq!(world.pool.slots[ENEMY].out_of_reach.0, 0, "{who}");
    }

    let mut versus = stage_with(&db, -60, |_| ());
    versus.mode = GameMode::Vs;
    run(&mut versus, &db, 3);
    assert_eq!(versus.pool.slots[ENEMY].out_of_reach.0, 0);

    // A seat of the players.
    let mut world = stage_with(&db, 900, |_| ());
    put_enemy(&mut world, &db, 1, -60, |_| ());
    run(&mut world, &db, 3);
    assert_eq!(world.pool.slots[1].out_of_reach.0, 0);
}

#[test]
fn the_count_restarts_with_every_return_and_every_new_enemy() {
    let db = synthetic_db();
    let mut world = stage_with(&db, -60, |_| ());
    run(&mut world, &db, OUT_OF_REACH_TICKS - 1);
    stand_at(&mut world.pool.slots[ENEMY], 5);
    run(&mut world, &db, 1);
    assert_eq!(world.pool.slots[ENEMY].out_of_reach.0, 0);
    stand_at(&mut world.pool.slots[ENEMY], -60);
    run(&mut world, &db, OUT_OF_REACH_TICKS - 1);
    assert!(world.pool.exists[ENEMY]);

    // The next one of a queue takes over the slot in the tick in which the last one left it.
    put_enemy(&mut world, &db, ENEMY, -60, |_| ());
    run(&mut world, &db, OUT_OF_REACH_TICKS - 1);
    assert!(world.pool.exists[ENEMY]);
}

/// Both sides of a match see the enemy go in the same tick, also after one of them has rolled back.
#[test]
fn a_snapshot_keeps_the_count() {
    let db = synthetic_db();
    let mut world = stage_with(&db, -60, |_| ());
    run(&mut world, &db, OUT_OF_REACH_TICKS - 4);
    // Left over from another match.
    let mut snapshot = stage_with(&db, 900, |_| ());
    snapshot.copy_from(&world);
    let timeline = |world: &mut WorldState| -> Vec<(bool, u64)> {
        let tick = |_| {
            run(world, &db, 1);
            (world.pool.exists[ENEMY], world.state_hash64())
        };
        (0..8).map(tick).collect()
    };
    let first = timeline(&mut world);
    let stays = first.iter().filter(|(here, _)| *here).count();
    assert_eq!(stays, 3);
    world.copy_from(&snapshot);
    assert_eq!(timeline(&mut world), first);

    // A machine that has lost count is found out before the enemy goes.
    let mut other = snapshot.clone();
    other.pool.slots[ENEMY].out_of_reach.0 -= 1;
    assert_ne!(other.state_hash64(), snapshot.state_hash64());
}

/// The ticks for which the last enemy of a phase stays, up to [`LONG`]. It starts at `x` with the move
/// it came on with. Everybody else is gone. A player stands aside and never dies.
fn last_one_stays(edition: Edition, (stage, phase): (u32, u32), x: i32) -> u32 {
    const LAST: Option<&str> = Some("last");
    let db = DistDir::locate().load_edition_db(edition);
    let mut world = WorldState::new(edition);
    world.reset_match();
    world.mode = GameMode::Stage;
    let background = stage as usize / 10 + 1;
    world.set_background(&db.backgrounds[background], background);
    assert!(world.spawn_fighter(&db, 0, 1, 1, 600, 400, true));
    world.start_stage(stage);
    if let Some(before) = phase.checked_sub(1) {
        let runtime = &mut world.stage_runtime;
        (runtime.current_phase, runtime.phase_spawned) = (before, true);
        runtime.phase_clear = true;
    }
    world.step_frame(&db, &FrameInput::default());
    let came_on_without_hp = |world: &WorldState, slot: usize| {
        let object = &world.pool.slots[slot];
        world.pool.exists[slot] && object.team == 5 && object.max_hp == 0
    };
    let last = (ENEMY..world.pool.slots.len())
        .find(|&slot| came_on_without_hp(&world, slot))
        .expect("somebody comes on");
    world.pool.slots[last].set_tag("last");
    stand_at(&mut world.pool.slots[last], x);
    for tick in 0..LONG {
        // The next one of the queue may take over the slot at once.
        let here = |world: &WorldState, slot: usize| world.pool.slots[slot].tag_str() == LAST;
        if !(world.pool.exists[last] && here(&world, last)) {
            return tick;
        }
        for slot in ENEMY..world.pool.slots.len() {
            if came_on_without_hp(&world, slot) && !here(&world, slot) {
                world.pool.exists[slot] = false;
            }
        }
        let player = &mut world.pool.slots[0];
        (player.hp, player.dark_hp) = (500, 500);
        world.step_frame(&db, &FrameInput::default());
        assert_eq!(world.stage_runtime.current_phase, phase);
    }
    LONG
}

/// Kate's first edition 4-7: Firzen fires his beam into the stage from beyond the bound. With 0 HP he
/// gets back more MP than it costs.
#[test]
#[ignore = "needs the real game data in dist/"]
fn the_beam_from_outside_of_ver1_4_7_ends() {
    assert!(last_one_stays(Edition::Kate1, (36, 3), 1290) < SOON_AFTER);
}

/// Kate's first edition 4-1: Firen runs through the stage in flames, up to the edge, and on the spot
/// there.
#[test]
#[ignore = "needs the real game data in dist/"]
fn the_runner_at_the_edge_of_ver1_4_1_ends() {
    assert!(last_one_stays(Edition::Kate1, (30, 4), -90) < SOON_AFTER);
}

/// Kate's second edition 4-8: a dragon drifts to the right with every round of its move.
#[test]
#[ignore = "needs the real game data in dist/"]
fn the_dragon_beyond_the_edge_of_ver2_4_8_ends() {
    assert!(last_one_stays(Edition::Kate2, (37, 0), 2600) < LONG);
}
