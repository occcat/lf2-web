//! Hit pauses that renew each other must end, see `MAX_PAUSE_TICKS`.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState, MAX_PAUSE_TICKS, PAUSE_BREAK_TICKS};

const FIGHTER: u32 = 1;
const BALL: u32 = 200;
/// One frame per tick, over and over.
const STEPS: std::ops::Range<u32> = 20..80;
const FALLING: u32 = 180;
const SWEEP: u32 = 300;
const VICTIM: usize = 0;

/// `SWEEP` has the attack of frame 300 of Kate's BanditEX, which hits the same body every four ticks.
fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\nid: 200 type: 3 file: data\\ball.dat\n\
          <object_end>\n<background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let frame = |id: u32, state: u32, wait: u32, next: u32, extra: &str| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} <frame_end>\n"
        )
    };
    let body = "bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:";
    let mut fighter = frame(0, 0, 3, 0, body);
    let mut ball = String::new();
    for id in STEPS {
        let next = if id + 1 == STEPS.end {
            STEPS.start
        } else {
            id + 1
        };
        fighter += &frame(id, 3, 0, next, "");
        ball += &frame(id, 3000, 0, next, "");
    }
    for id in [180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 191] {
        fighter += &frame(id, 12, 3, 0, body);
    }
    fighter += &frame(230, 14, 3000, 230, "");
    fighter += &frame(231, 14, 3000, 231, "");
    fighter += &frame(
        SWEEP,
        6,
        30,
        SWEEP,
        "itr: kind: 0 x: -50 y: 0 w: 179 h: 109 dvx: 20 dvy: 5 fall: 70 vrest: 4 bdefend: 60 \
         injury: 15 zwidth: 30 itr_end:",
    );
    for (name, frames) in [("fighter", fighter), ("ball", ball)] {
        let text = format!("<bmp_begin>\nname: {name}\n<bmp_end>\n{frames}");
        vfs.write_file(&format!("data/{name}.dat"), encrypt_dat(text.as_bytes()));
    }
    AssetDb::load_from_vfs(Edition::Kate3, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn place(
    world: &mut WorldState,
    db: &AssetDb,
    slot: usize,
    id: u32,
    team: u32,
    frame: u32,
    y: i32,
) {
    let object = &mut world.pool.slots[slot];
    object.reset();
    object.file_idx = db.file_idx_by_id(id).expect("known id");
    (object.team, object.owner) = (team, slot as i32);
    (object.hp, object.max_hp) = (500, 500);
    (object.x, object.y, object.z) = (500, y, 420);
    (object.x_position, object.y_position, object.z_position) = (500.0, f64::from(y), 420.0);
    (object.frame_id1, object.frame_id2) = (frame, frame);
    world.pool.exists[slot] = true;
}

fn arena(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Kate3);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    world
}

#[test]
fn bodies_that_two_attackers_keep_in_the_air_come_down() {
    let db = synthetic_db();
    let mut world = arena(&db);
    let (bodies, attackers) = ([VICTIM, 1], [20, 21]);
    for slot in bodies {
        place(&mut world, &db, slot, FIGHTER, 1, FALLING, -300);
    }
    for slot in attackers {
        place(&mut world, &db, slot, FIGHTER, 2, SWEEP, -300);
    }
    // Each attacker hits the two bodies in turn, before the pause of the last hit is over.
    world.pool.slots[bodies[0]].vrest_of_objects[attackers[1]] = 2;
    world.pool.slots[bodies[1]].vrest_of_objects[attackers[0]] = 2;
    let mut longest = 0;
    let landed = (0..600).find(|_| {
        world.step_frame(&db, &FrameInput::default());
        longest = longest.max(world.pause_timers.0[VICTIM]);
        bodies.iter().all(|&slot| world.pool.slots[slot].y == 0)
    });
    // Without the limit they hang there until the test ends.
    assert_eq!(longest, MAX_PAUSE_TICKS, "the attackers lost them early");
    assert!(landed.is_some(), "still at {}", world.pool.slots[VICTIM].y);
}

/// The ticks in which the object moved on to another frame, while something renews its pause in
/// every tick.
fn moves(db: &AssetDb, id: u32, ticks: i16) -> Vec<i16> {
    let mut world = arena(db);
    place(&mut world, db, VICTIM, id, 1, STEPS.start, 0);
    (1..=ticks)
        .filter(|_| {
            let before = world.pool.slots[VICTIM].frame_id1;
            world.pool.slots[VICTIM].shaking = 3;
            world.step_frame(db, &FrameInput::default());
            world.pool.slots[VICTIM].frame_id1 != before
        })
        .collect()
}

#[test]
fn a_pause_lasts_up_to_the_limit_and_then_takes_a_break() {
    let db = synthetic_db();
    assert_eq!(moves(&db, FIGHTER, MAX_PAUSE_TICKS), []);
    let round = MAX_PAUSE_TICKS + PAUSE_BREAK_TICKS;
    let first: Vec<i16> = (MAX_PAUSE_TICKS + 1..=round).collect();
    assert_eq!(moves(&db, FIGHTER, round + MAX_PAUSE_TICKS), first);
}

#[test]
fn a_short_gap_starts_the_count_anew() {
    let db = synthetic_db();
    let mut world = arena(&db);
    place(&mut world, &db, VICTIM, FIGHTER, 1, STEPS.start, 0);
    for tick in 0..10 * MAX_PAUSE_TICKS {
        let gap = tick % MAX_PAUSE_TICKS == 0;
        world.pool.slots[VICTIM].shaking = if gap { 0 } else { 3 };
        world.step_frame(&db, &FrameInput::default());
        let timer = world.pause_timers.0[VICTIM];
        assert!((0..MAX_PAUSE_TICKS).contains(&timer), "{tick} {timer}");
    }
}

#[test]
fn only_characters_have_the_limit() {
    let db = synthetic_db();
    let mut world = arena(&db);
    place(&mut world, &db, 60, BALL, 1, STEPS.start, -50);
    for _ in 0..2 * MAX_PAUSE_TICKS {
        world.pool.slots[60].shaking = 3;
        world.step_frame(&db, &FrameInput::default());
        assert_eq!(world.pause_timers.0[60], 0);
    }
}
