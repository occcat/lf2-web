//! Objects on frame numbers their `.dat` never defines: the original reads those frames as blank
//! records, so everything that can move keeps moving and nothing lingers as a bare shadow.

use lf2_core::{Edition, GameMode, MemoryVfs, BROKEN_WEAPON_DAT, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, SimObserver, WorldState};

const FIGHTER: u32 = 1;
const STONE: u32 = 150;
const BALL: u32 = 200;
/// A projectile without the rebound frames 20 and 30.
const WISP: u32 = 201;
/// Projectiles in state 3005 and 3006.
const WIND: u32 = 202;
const SKULL: u32 = 203;
/// Defined by none of the objects below.
const UNDEFINED: u32 = 100;
/// Fighter frames whose `next` throws a stone / a ball onto `UNDEFINED`.
const THROWS_STONE: u32 = 60;
const THROWS_BALL: u32 = 62;
const BURNING: u32 = 203;
const DIZZY: u32 = 226;
const PUNCH: u32 = 65;
/// Fighter frame whose `next` is `UNDEFINED`.
const DEAD_END: u32 = 70;
/// What earlier hits must have left on a projectile for `PUNCH` to knock it down: unlike a
/// fighter's, its fall is never rounded up, so the sum has to be exactly 80.
const KNOCKDOWN_FALL: i32 = 10;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
id: 150 type: 1 file: data\stone.dat
id: 200 type: 3 file: data\ball.dat
id: 201 type: 3 file: data\wisp.dat
id: 202 type: 3 file: data\wind.dat
id: 203 type: 3 file: data\skull.dat
id: 999 type: 5 file: data\broken_weapon.dat
<object_end>
<background>
id: 0 file: bg\arena.dat
<background_end>
"#
        .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );

    let mut fighter = String::from(
        "<bmp_begin>\nname: Fighter\nwalking_frame_rate 3\nwalking_speed 4.0\n\
         walking_speedz 2.0\nrunning_frame_rate 3\nrunning_speed 8.0\nrunning_speedz 2.0\n\
         jump_height -16.0\njump_distance 8.0\njump_distancez 3.0\n<bmp_end>\n",
    );
    let body = "bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end:";
    let mut frame = |id: u32, state: u32, wait: u32, next: i32, extra: &str| {
        fighter.push_str(&format!(
            "<frame> {id} f pic: {id} state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} {body} <frame_end>\n"
        ));
    };
    (0..4).for_each(|id| frame(id, 0, 3, 999, ""));
    (5..9).for_each(|id| frame(id, 1, 3, 999, ""));
    let throw = |oid, y| {
        format!("opoint: kind: 1 x: 60 y: {y} action: {UNDEFINED} dvx: 0 dvy: 0 oid: {oid} facing: 0 opoint_end:")
    };
    frame(THROWS_STONE, 3, 0, THROWS_STONE as i32 + 1, "");
    frame(THROWS_STONE + 1, 3, 3, 999, &throw(STONE, 19));
    frame(THROWS_BALL, 3, 0, THROWS_BALL as i32 + 1, "");
    frame(THROWS_BALL + 1, 3, 3, 999, &throw(BALL, 40));
    frame(
        PUNCH,
        3,
        3,
        999,
        "itr: kind: 0 x: 40 y: 15 w: 60 h: 50 dvx: 6 fall: 70 injury: 30 itr_end:",
    );
    frame(DEAD_END, 3, 3, UNDEFINED as i32, "");
    frame(BURNING, 18, 3, 203, "");
    frame(DIZZY, 16, 3, 226, "");
    frame(212, 4, 3, 0, "");
    frame(215, 6, 3, 999, "");
    frame(219, 6, 3, 999, "");
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));

    vfs.write_file(
        "data/stone.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Stone\nweapon_hp: 200\nweapon_drop_hurt: 10\n<bmp_end>\n\
              <frame> 0 air pic: 0 state: 1000 wait: 3 next: 0 centerx: 20 centery: 20 \
              bdy: kind: 0 x: 0 y: 0 w: 40 h: 40 bdy_end: <frame_end>\n\
              <frame> 60 ground pic: 1 state: 1004 wait: 3 next: 60 centerx: 20 centery: 20 <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/ball.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Ball\n<bmp_end>\n\
              <frame> 0 fly pic: 0 state: 3000 wait: 3 next: 0 centerx: 20 centery: 20 \
              bdy: kind: 0 x: 0 y: 0 w: 40 h: 40 bdy_end: <frame_end>\n\
              <frame> 20 hit pic: 1 state: 3000 wait: 3 next: 1000 centerx: 20 centery: 20 <frame_end>\n\
              <frame> 30 rebound pic: 2 state: 3000 wait: 3 next: 1000 centerx: 20 centery: 20 <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/wisp.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Wisp\n<bmp_end>\n\
              <frame> 0 fly pic: 0 state: 3000 wait: 3 next: 0 centerx: 20 centery: 20 \
              bdy: kind: 0 x: 0 y: 0 w: 40 h: 40 bdy_end: <frame_end>\n",
        ),
    );
    // Like vanilla's henry_wind.dat and julian_ball2.dat, which nothing deflects while they fly.
    for (file, state) in [("data/wind.dat", 3005), ("data/skull.dat", 3006)] {
        vfs.write_file(
            file,
            encrypt_dat(
                format!(
                    "<bmp_begin>\nname: Blast\n<bmp_end>\n\
                     <frame> 0 fly pic: 0 state: {state} wait: 3 next: 0 centerx: 20 centery: 20 \
                     bdy: kind: 0 x: 0 y: 0 w: 40 h: 40 bdy_end: <frame_end>\n\
                     <frame> 20 hit pic: 1 state: 3002 wait: 3 next: 1000 centerx: 20 centery: 20 <frame_end>\n\
                     <frame> 30 rebound pic: 2 state: 3003 wait: 3 next: 1000 centerx: 20 centery: 20 <frame_end>\n"
                )
                .as_bytes(),
            ),
        );
    }
    // The boss is born on a frame the fighter does not define.
    vfs.write_file(
        "data/stage.dat",
        encrypt_dat(
            format!(
                "<stage> id: 0\n<phase> bound: 1500\n\
                 id: {FIGHTER} hp: 1200 act: {UNDEFINED} x: 700 <boss>\n<phase_end>\n<stage_end>\n"
            )
            .as_bytes(),
        ),
    );
    // Like NTSD's: puff 140 exists, 141 does not.
    vfs.write_file(
        "data/broken_weapon.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Broken\n<bmp_end>\n\
              <frame> 101 disappear pic: 0 state: 9998 wait: 0 next: 1000 <frame_end>\n\
              <frame> 140 puff pic: 1 state: 3005 wait: 3 next: 1000 <frame_end>\n",
        ),
    );

    AssetDb::load_from_vfs(
        Edition::Vanilla,
        &vfs,
        "data/data.txt",
        Some("data/stage.dat"),
    )
    .expect("synthetic db")
}

/// A lone human fighter in slot 0, so no AI interferes.
fn world_with_fighter(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 400, 420, true));
    world
}

fn enter_frame(world: &mut WorldState, slot: usize, frame: u32) {
    world.pool.slots[slot].frame_id1 = frame;
    world.pool.slots[slot].wait_counter = 0;
}

fn find(world: &WorldState, db: &AssetDb, id: u32) -> Option<usize> {
    let file_idx = db.file_idx_by_id(id);
    (0..MAX_OBJECTS)
        .find(|&i| world.pool.exists[i] && Some(world.pool.slots[i].file_idx) == file_idx)
}

fn place(world: &mut WorldState, db: &AssetDb, id: u32, frame: u32, x: i32, y: i32) -> usize {
    let slot = world.pool.find_free_slot(50).expect("free slot").as_usize();
    let obj = &mut world.pool.slots[slot];
    obj.reset();
    obj.file_idx = db.file_idx_by_id(id).expect("known id");
    obj.facing = FACING_RIGHT;
    (obj.x, obj.y, obj.z) = (x, y, 420);
    (obj.x_position, obj.y_position, obj.z_position) = (f64::from(x), f64::from(y), 420.0);
    (obj.frame_id1, obj.frame_id2) = (frame, frame);
    (obj.frame_id3, obj.frame_id4) = (frame, frame);
    world.pool.exists[slot] = true;
    slot
}

#[test]
fn stone_thrown_onto_an_undefined_frame_falls_and_lands() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    enter_frame(&mut world, 0, THROWS_STONE);
    world.step_frame(&db, &FrameInput::default());
    let stone = find(&world, &db, STONE).expect("opoint spawned the stone");
    // A blank frame is in state 0, which sends whatever is in the air to 212, undefined as well.
    assert_eq!(world.pool.slots[stone].frame_id1, 212);

    let mut fall = vec![world.pool.slots[stone].y];
    while world.pool.slots[stone].frame_id1 != 60 {
        assert!(fall.len() < 30, "still airborne: {fall:?}");
        world.step_frame(&db, &FrameInput::default());
        fall.push(world.pool.slots[stone].y);
    }
    assert_eq!(fall, [-60, -60, -58, -54, -49, -43, -34, -24, -12, 0]);
    assert!(world.pool.exists[stone]);
}

/// Ids of the objects released by an `opoint`.
#[derive(Default)]
struct Released(Vec<u32>);

impl SimObserver for Released {
    fn on_opoint_spawn(&mut self, _owner: i32, id: u32) {
        self.0.push(id);
    }
}

/// The original leaves them hanging as bare shadows. Taking them away is the port's own rule.
#[test]
fn objects_that_can_never_leave_an_undefined_frame_are_removed() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    // At rest on the ground the stone cannot land, and a ball has no gravity at all.
    let resting = place(&mut world, &db, STONE, UNDEFINED, 700, 0);
    let falling = place(&mut world, &db, STONE, UNDEFINED, 800, -200);
    enter_frame(&mut world, 0, THROWS_BALL);
    let mut released = Released::default();
    world.step_battle_frame(&db, &FrameInput::default(), &mut released);
    assert!(!world.pool.exists[resting]);
    assert!(world.pool.exists[falling]);
    assert_eq!(released.0, [BALL]);
    assert!(find(&world, &db, BALL).is_none());
}

#[test]
fn a_held_weapon_survives_an_undefined_frame() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    let stone = place(&mut world, &db, STONE, UNDEFINED, 400, 0);
    (
        world.pool.slots[0].weapon_type,
        world.pool.slots[0].weapon_id,
    ) = (1, stone as i32);
    (
        world.pool.slots[stone].weapon_type,
        world.pool.slots[stone].holder_id,
    ) = (-1, 0);
    for _ in 0..30 {
        world.step_frame(&db, &FrameInput::default());
    }
    assert!(world.pool.exists[stone]);
    assert_eq!(world.pool.slots[stone].frame_id1, UNDEFINED);
}

/// `0x0041BC90` looks for states 18 and 19 only.
#[test]
fn the_dizzy_do_not_smoke() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    for tick in 0..200 {
        enter_frame(&mut world, 0, if tick % 4 == 3 { 0 } else { DIZZY });
        world.step_frame(&db, &FrameInput::default());
        assert_eq!(world.pool.exists.iter().filter(|&&e| e).count(), 1);
    }
}

#[test]
fn new_smoke_drifts_a_little_towards_the_viewer() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    for frame in [BURNING, 0] {
        enter_frame(&mut world, 0, frame);
        world.step_frame(&db, &FrameInput::default());
    }
    let smoke = (50..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]);
    let speeds: Vec<f64> = smoke
        .map(|slot| world.pool.slots[slot].z_velocity)
        .collect();
    assert_eq!(speeds, [0.1; 7]);
}

#[test]
fn burning_smoke_only_uses_defined_frames() {
    let db = synthetic_db();
    let broken = &db.file_by_id(BROKEN_WEAPON_DAT).unwrap().1.frames;
    let mut world = world_with_fighter(&db);
    let mut puffs = 0;
    for _ in 0..200 {
        // Burning -> standing emits seven puffs, staying on fire emits one now and then.
        enter_frame(&mut world, 0, BURNING);
        world.step_frame(&db, &FrameInput::default());
        enter_frame(&mut world, 0, 0);
        world.step_frame(&db, &FrameInput::default());
        for slot in 50..MAX_OBJECTS {
            if world.pool.exists[slot] {
                puffs += 1;
                assert!(broken.is_present(world.pool.slots[slot].frame_id1 as i32));
            }
        }
    }
    assert!(puffs > 200, "only {puffs} puffs seen");

    // Whatever is still drifting burns out, leaving the fighter alone.
    for _ in 0..30 {
        world.step_frame(&db, &FrameInput::default());
    }
    assert_eq!(world.pool.exists.iter().filter(|&&e| e).count(), 1);
}

#[test]
fn projectile_without_knockdown_frames_is_still_deflected() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    let ball = place(&mut world, &db, BALL, 0, 460, -40);
    world.pool.slots[ball].team = 2;
    enter_frame(&mut world, 0, PUNCH);
    world.pool.slots[ball].fall = KNOCKDOWN_FALL;
    world.step_frame(&db, &FrameInput::default());
    assert_eq!(world.pool.slots[ball].team, 1);
    assert_eq!(world.pool.slots[ball].frame_id1, 30);
}

/// States 3005 and 3006 shrug off ordinary hits. A knockdown first picks frame 180 / 186, and the
/// original then reads the state of that undefined frame, so it deflects them after all.
#[test]
fn a_knockdown_deflects_projectiles_that_ignore_ordinary_hits() {
    let db = synthetic_db();
    for id in [WIND, SKULL] {
        for (fall, expected) in [(0, 0), (KNOCKDOWN_FALL, 30)] {
            let mut world = world_with_fighter(&db);
            let blast = place(&mut world, &db, id, 0, 460, -40);
            world.pool.slots[blast].team = 2;
            world.pool.slots[blast].fall = fall;
            enter_frame(&mut world, 0, PUNCH);
            world.step_frame(&db, &FrameInput::default());
            let struck = &world.pool.slots[blast];
            assert_eq!(struck.frame_id1, expected, "object {id}, fall {fall}");
            assert_eq!(struck.team, if expected == 30 { 1 } else { 2 });

            for _ in 0..10 {
                world.step_frame(&db, &FrameInput::default());
            }
            assert_eq!(world.pool.exists[blast], expected == 0, "object {id}");
        }
    }
}

#[test]
fn a_projectile_without_rebound_frames_vanishes_when_struck() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    let wisp = place(&mut world, &db, WISP, 0, 460, -40);
    world.pool.slots[wisp].team = 2;
    enter_frame(&mut world, 0, PUNCH);
    world.step_frame(&db, &FrameInput::default());
    assert_eq!(world.pool.slots[wisp].team, 1);
    assert_ne!(world.pool.slots[wisp].frame_id1, 0);
    for _ in 0..10 {
        world.step_frame(&db, &FrameInput::default());
    }
    assert!(!world.pool.exists[wisp]);
}

/// A struck weapon tumbles on a random frame out of 0..16, and the stone only defines frame 0.
#[test]
fn a_struck_weapon_without_tumbling_frames_lands_again() {
    let db = synthetic_db();
    let mut undefined_tumbles = 0;
    for seed in 1..=12 {
        let mut world = world_with_fighter(&db);
        world.rng.reseed(seed);
        let stone = place(&mut world, &db, STONE, 0, 460, -40);
        enter_frame(&mut world, 0, PUNCH);
        for _ in 0..90 {
            world.step_frame(&db, &FrameInput::default());
            let frame = world.pool.slots[stone].frame_id1;
            undefined_tumbles += u32::from(frame != 60 && frame != 0);
        }
        assert!(world.pool.exists[stone], "seed {seed}");
        assert_eq!(world.pool.slots[stone].team, 1, "seed {seed}: missed");
        assert_eq!(world.pool.slots[stone].frame_id1, 60, "seed {seed}");
    }
    assert!(undefined_tumbles > 0);
}

#[test]
fn a_stage_boss_born_on_an_undefined_frame_joins_the_fight() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    world.start_stage(0);
    world.step_frame(&db, &FrameInput::default());
    let boss = (8..MAX_OBJECTS)
        .find(|&i| world.pool.exists[i])
        .expect("the phase spawned its boss");
    assert_eq!(world.pool.slots[boss].frame_id1, UNDEFINED);

    // It blinks through the first ticks, then has to be on its feet and in reach.
    for _ in 0..60 {
        world.step_frame(&db, &FrameInput::default());
    }
    let fighter = &db.file_by_id(FIGHTER).unwrap().1.frames;
    assert!(world.pool.exists[boss]);
    assert_eq!(world.pool.slots[boss].hp, 1200);
    assert!(fighter.is_present(world.pool.slots[boss].frame_id1 as i32));

    let (x, z) = (world.pool.slots[0].x + 40, world.pool.slots[0].z);
    let target = &mut world.pool.slots[boss];
    (target.x, target.z) = (x, z);
    (target.x_position, target.z_position) = (f64::from(x), f64::from(z));
    world.pool.slots[0].facing = FACING_RIGHT;
    enter_frame(&mut world, 0, PUNCH);
    world.step_frame(&db, &FrameInput::default());
    world.step_frame(&db, &FrameInput::default());
    assert!(world.pool.slots[boss].hp < 1200);
}

#[test]
fn fighter_recovers_from_a_move_that_ends_on_an_undefined_frame() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    enter_frame(&mut world, 0, DEAD_END);
    for _ in 0..8 {
        world.step_frame(&db, &FrameInput::default());
    }
    assert_eq!(world.pool.slots[0].frame_id1, UNDEFINED);
    let mut left = FrameInput::default();
    left.slot_inputs[0] = Some(InputState {
        left: true,
        ..InputState::default()
    });
    world.step_frame(&db, &left);
    world.step_frame(&db, &left);
    assert!((5..9).contains(&world.pool.slots[0].frame_id1));
}

#[test]
fn fighter_recovers_from_an_undefined_frame() {
    let db = synthetic_db();

    let mut world = world_with_fighter(&db);
    enter_frame(&mut world, 0, UNDEFINED);
    let mut right = FrameInput::default();
    right.slot_inputs[0] = Some(InputState {
        right: true,
        ..InputState::default()
    });
    world.step_frame(&db, &right);
    world.step_frame(&db, &right);
    let fighter = &world.pool.slots[0];
    assert!(
        (5..9).contains(&fighter.frame_id1),
        "frame {}",
        fighter.frame_id1
    );

    let mut world = world_with_fighter(&db);
    enter_frame(&mut world, 0, UNDEFINED);
    (world.pool.slots[0].y, world.pool.slots[0].y_position) = (-60, -60.0);
    world.step_frame(&db, &FrameInput::default());
    assert_eq!(world.pool.slots[0].frame_id1, 212);
    for _ in 0..30 {
        world.step_frame(&db, &FrameInput::default());
    }
    assert_eq!(world.pool.slots[0].y, 0);
    assert!(world.pool.slots[0].frame_id1 < 4);
}

#[test]
fn an_out_of_range_frame_still_ends_the_object() {
    let db = synthetic_db();
    let mut world = world_with_fighter(&db);
    let blank = place(&mut world, &db, STONE, UNDEFINED, 700, -200);
    let out_of_range = place(&mut world, &db, STONE, 500, 800, -200);
    world.step_frame(&db, &FrameInput::default());
    assert!(world.pool.exists[blank]);
    assert!(!world.pool.exists[out_of_range]);
}
