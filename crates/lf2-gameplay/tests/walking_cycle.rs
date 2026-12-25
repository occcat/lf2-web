//! The walking cycle picks the frame anew on every tick. Unlike in the original, such a step does not
//! count towards the `wait` of the frame it leads to, see `docs/original-parity.md`. Every other way
//! to set a frame from outside does, which `original_timing.rs` pins down.

use lf2_core::{Edition, GameMode, MemoryVfs, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, WorldState};

const FIGHTER: u32 = 1;
const STONE: u32 = 150;
const STAR: u32 = 219;
const STANDING: u32 = 0;
const WALKING: [u32; 4] = [5, 6, 7, 8];
const CARRYING: [u32; 4] = [12, 13, 14, 15];
const RUNNING: [u32; 3] = [9, 10, 11];
const PUNCH: [u32; 2] = [60, 65];
const RECOVERY: u32 = 70;
/// Ticks that the cycle stays on each frame.
const RATE: usize = 3;

/// Walking frames last for as many ticks as the cycle stays on them, and then lead to standing.
/// They and the running frames release a star.
fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\nid: 150 type: 2 file: data\\stone.dat\n\
          id: 219 type: 3 file: data\\star.dat\n\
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
    let release = format!(
        "opoint: kind: 1 x: 40 y: 40 action: 40 dvx: 0 dvy: 0 oid: {STAR} facing: 0 opoint_end:"
    );
    let mut fighter = frame(STANDING, 0, 3, STANDING, "");
    for id in WALKING.into_iter().chain(CARRYING) {
        fighter += &frame(id, 1, RATE as u32 - 1, 999, &release);
    }
    for id in RUNNING {
        fighter += &frame(id, 2, RATE as u32, STANDING, &release);
    }
    for id in PUNCH {
        fighter += &frame(id, 3, 2, RECOVERY, "");
    }
    fighter += &frame(RECOVERY, 3, 90, 999, "");
    let stone = frame(20, 2000, 90, 20, "");
    let star = frame(40, 3005, 90, 1000, "");
    for (file, name, frames) in [
        ("data/fighter.dat", "Fighter", fighter),
        ("data/stone.dat", "Stone", stone),
        ("data/star.dat", "Star", star),
    ] {
        let dat = format!(
            "<bmp_begin>\nname: {name}\nwalking_frame_rate {RATE}\nwalking_speed 4.0\n\
             walking_speedz 2.0\nrunning_frame_rate {RATE}\nrunning_speed 8.0\nrunning_speedz 1.0\n\
             heavy_walking_speed 3.0\nheavy_walking_speedz 1.0\n<bmp_end>\n{frames}"
        );
        vfs.write_file(file, encrypt_dat(dat.as_bytes()));
    }
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn world_with_fighter(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 600, 400, true));
    world
}

const NOTHING: InputState = InputState {
    up: false,
    down: false,
    left: false,
    right: false,
    attack: false,
    jump: false,
    defend: false,
};
const RIGHT: InputState = InputState {
    right: true,
    ..NOTHING
};
const DOWN: InputState = InputState {
    down: true,
    ..NOTHING
};

/// Frame of the fighter after each of the ticks.
fn play<const N: usize>(world: &mut WorldState, db: &AssetDb, keys: [InputState; N]) -> [u32; N] {
    keys.map(|keys| {
        let mut input = FrameInput::default();
        input.slot_inputs[0] = Some(keys);
        world.step_frame(db, &input);
        world.pool.slots[0].frame_id1
    })
}

fn stars(world: &WorldState, db: &AssetDb) -> usize {
    let star = db.file_idx_by_id(STAR).expect("known id");
    (0..MAX_OBJECTS)
        .filter(|&i| world.pool.exists[i] && world.pool.slots[i].file_idx == star)
        .count()
}

/// Two rounds of the cycle, there and back, without a single standing frame in between.
fn two_rounds([a, b, c, d]: [u32; 4]) -> Vec<u32> {
    let steps = [a, b, c, d, c, b].repeat(2);
    steps.into_iter().flat_map(|frame| [frame; RATE]).collect()
}

#[test]
fn a_walking_fighter_does_not_fall_back_to_standing() {
    let db = synthetic_db();
    for keys in [RIGHT, DOWN] {
        let mut world = world_with_fighter(&db);
        // The cycle counts its steps from one.
        let frames = play(&mut world, &db, [keys; 2 * 6 * RATE - 1]);
        assert_eq!(frames[..], two_rounds(WALKING)[1..], "{keys:?}");
    }
}

#[test]
fn neither_does_one_who_carries_something_heavy() {
    let db = synthetic_db();
    for keys in [RIGHT, DOWN] {
        let mut world = world_with_fighter(&db);
        let stone = &mut world.pool.slots[60];
        stone.reset();
        stone.file_idx = db.file_idx_by_id(STONE).expect("known id");
        stone.frame_id1 = 20;
        (stone.weapon_type, stone.holder_id) = (-2, 0);
        world.pool.exists[60] = true;
        (
            world.pool.slots[0].weapon_type,
            world.pool.slots[0].weapon_id,
        ) = (2, 60);
        world.pool.slots[0].frame_id1 = CARRYING[0];
        let frames = play(&mut world, &db, [keys; 2 * 6 * RATE - 1]);
        assert_eq!(frames[..], two_rounds(CARRYING)[1..], "{keys:?}");
    }
}

/// The exception belongs to the step of the cycle and not to the frame.
#[test]
fn a_walking_frame_set_by_anything_else_counts_its_first_tick() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    world.pool.slots[0].frame_id1 = WALKING[0];
    let frames = play(&mut world, &db, [NOTHING; RATE]);
    assert_eq!(frames, [WALKING[0], WALKING[0], STANDING]);
    assert_eq!(stars(&world, &db), 0);
}

/// Pressing attack replaces the frame that the cycle chose on the same tick.
#[test]
fn a_punch_lasts_as_long_out_of_walking_as_out_of_standing() {
    let db = synthetic_db();
    let lasts = |before: InputState| {
        let mut world = world_with_fighter(&db);
        play(&mut world, &db, [before; 4]);
        let punch = InputState {
            attack: true,
            ..before
        };
        let frames = play(&mut world, &db, [punch; 6]);
        assert!(PUNCH.contains(&frames[0]), "{frames:?}");
        frames.iter().filter(|frame| PUNCH.contains(frame)).count()
    };
    assert_eq!((lasts(NOTHING), lasts(RIGHT)), (2, 2));
}

/// An `opoint` fires on the tick that a frame does not count. Each step of the walking cycle
/// therefore releases its star, but running remains as in the original.
#[test]
fn walking_frames_release_what_running_ones_do_not() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    play(&mut world, &db, [RIGHT; 6 * RATE - 1]);
    assert_eq!(stars(&world, &db), 6);

    let mut world = world_with_fighter(&db);
    let frames = play(&mut world, &db, [RIGHT, NOTHING, RIGHT]);
    assert_eq!(frames, [WALKING[0], WALKING[0], RUNNING[0]]);
    let released = stars(&world, &db);
    let frames = play(&mut world, &db, [NOTHING; 4 * RATE]);
    assert!(
        frames.iter().all(|frame| RUNNING.contains(frame)),
        "{frames:?}"
    );
    assert_eq!(stars(&world, &db), released);
}
