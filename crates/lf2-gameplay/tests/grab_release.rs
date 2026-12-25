//! A catcher whose pair is gone returns to frame 0, whatever its type (`0x00418C30`). Projectile
//! grabs are written around that rule: their frame 0 is where the grab winds down.

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const FIGHTER: u32 = 1;
/// Shaped like NTSD's Tsukuyomi crow 220: the grab frame loops until the pair breaks.
const CROW: u32 = 220;
/// Shaped like Kate's bat 225: a grab outside state 9 that keeps spawning.
const BAT: u32 = 225;
/// Shaped like Kate's arrow 260: the catch point of a frame outside state 9 names an injury.
const ARROW: u32 = 260;
const STANDING: u32 = 0;
const FALLING: u32 = 180;
const CAUGHT: u32 = 130;
const HOLD: u32 = 274;

fn synthetic_db() -> AssetDb {
    synthetic_db_of(Edition::Vanilla)
}

fn synthetic_db_of(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
id: 220 type: 3 file: data\crow.dat
id: 225 type: 3 file: data\bat.dat
id: 260 type: 3 file: data\arrow.dat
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
    vfs.write_file(
        "data/fighter.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Fighter\n<bmp_end>\n\
              <frame> 0 standing pic: 0 state: 0 wait: 3 next: 999 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 130 caught pic: 1 state: 10 wait: 3 next: 0 centerx: 40 centery: 79 \
              cpoint: kind: 2 x: 40 y: 40 cpoint_end: <frame_end>\n\
              <frame> 180 falling pic: 2 state: 12 wait: 3 next: 0 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 230 lying pic: 3 state: 14 wait: 30 next: 219 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 219 crouch pic: 4 state: 6 wait: 3 next: 999 centerx: 40 centery: 79 <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/crow.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Crow\n<bmp_end>\n\
              <frame> 0 terminate pic: 0 state: 3005 wait: 0 next: 1000 centerx: 40 centery: 82 <frame_end>\n\
              <frame> 274 torturing pic: 1 state: 9 wait: 60 next: 274 centerx: 40 centery: 82 \
              cpoint: kind: 1 x: 42 y: 30 injury: 5 vaction: 130 cover: 11 hurtable: 1 decrease: 3 \
              cpoint_end: <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/bat.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Bat\n<bmp_end>\n\
              <frame> 0 fly pic: 0 state: 3000 wait: 3 next: 0 centerx: 40 centery: 40 <frame_end>\n\
              <frame> 274 grab pic: 1 state: 3000 wait: 2 next: 274 centerx: 40 centery: 40 \
              cpoint: kind: 1 x: 7 y: 41 vaction: 130 hurtable: 1 cpoint_end: \
              opoint: kind: 1 x: 47 y: 43 action: 0 dvx: 0 dvy: 0 oid: 225 facing: 0 opoint_end: \
              <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/arrow.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Arrow\n<bmp_end>\n\
              <frame> 0 fly pic: 0 state: 3000 wait: 3 next: 0 centerx: 24 centery: 40 <frame_end>\n\
              <frame> 274 grab pic: 1 state: 3005 wait: 2 next: 274 centerx: 24 centery: 40 \
              cpoint: kind: 1 x: 60 y: 10 injury: 40 vaction: 130 hurtable: 0 cpoint_end: \
              <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A fighter in slot 0 held by projectile `id`, whose slot is returned.
fn held_by(db: &AssetDb, id: u32) -> (WorldState, usize) {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 400, 420, true));
    let slot = world.pool.find_free_slot(50).expect("free slot").as_usize();
    let catcher = &mut world.pool.slots[slot];
    catcher.reset();
    catcher.file_idx = db.file_idx_by_id(id).expect("known id");
    (catcher.team, catcher.facing) = (2, FACING_RIGHT);
    (catcher.x, catcher.z) = (400, 420);
    (catcher.x_position, catcher.z_position) = (400.0, 420.0);
    catcher.frame_id1 = HOLD;
    (catcher.cpoint_catcher, catcher.cpoint_hold_timer) = (0, 300);
    world.pool.exists[slot] = true;
    let victim = &mut world.pool.slots[0];
    (victim.frame_id1, victim.cpoint_caught) = (CAUGHT, slot as i32);
    (world, slot)
}

fn steps(world: &mut WorldState, db: &AssetDb, count: usize) {
    for _ in 0..count {
        world.step_frame(db, &FrameInput::default());
    }
}

#[test]
fn a_projectile_keeps_hold_while_the_pair_lasts() {
    let db = synthetic_db();
    let (mut world, crow) = held_by(&db, CROW);
    steps(&mut world, &db, 200);
    assert_eq!(world.pool.slots[crow].frame_id1, HOLD);
    assert_eq!(world.pool.slots[0].frame_id1, CAUGHT);
    assert!(world.pool.slots[0].hp < 500);
}

/// `0x004187B0` puts the victim in the hands of the catcher, and hurts it, on frames in state 9 only.
#[test]
fn a_projectile_outside_the_catching_state_neither_moves_nor_hurts_its_victim() {
    for edition in Edition::ALL {
        let db = synthetic_db_of(edition);
        let (mut world, arrow) = held_by(&db, ARROW);
        steps(&mut world, &db, 30);
        let victim = &world.pool.slots[0];
        assert_eq!((victim.x, victim.y, victim.z), (400, 0, 420), "{edition:?}");
        assert_eq!(victim.hp, 500, "{edition:?}");
        // They stay a pair all the same.
        assert_eq!(victim.frame_id1, CAUGHT, "{edition:?}");
        assert_eq!(world.pool.slots[arrow].frame_id1, HOLD, "{edition:?}");

        let (mut world, _) = held_by(&db, CROW);
        steps(&mut world, &db, 1);
        assert_ne!(world.pool.slots[0].z, 420, "{edition:?}");
        assert_eq!(world.pool.slots[0].hp, 495, "{edition:?}");
    }
}

#[test]
fn a_projectile_ends_its_grab_once_the_victim_is_gone() {
    let db = synthetic_db();
    // Knocked out of the hold by someone else, back on its feet, or removed altogether.
    for frame in [Some(FALLING), Some(STANDING), None] {
        let (mut world, crow) = held_by(&db, CROW);
        steps(&mut world, &db, 10);
        assert_eq!(world.pool.slots[crow].frame_id1, HOLD);
        match frame {
            Some(frame) => world.pool.slots[0].frame_id1 = frame,
            None => world.pool.exists[0] = false,
        }
        steps(&mut world, &db, 4);
        assert!(!world.pool.exists[crow], "victim on {frame:?}: still held");
    }
}

#[test]
fn a_grab_without_a_victim_stops_spawning() {
    let db = synthetic_db();
    let (mut world, bat) = held_by(&db, BAT);
    world.pool.slots[0].frame_id1 = STANDING;
    steps(&mut world, &db, 300);
    assert_eq!(world.pool.slots[bat].frame_id1, 0);
    let bats = (50..MAX_OBJECTS).filter(|&i| world.pool.exists[i]).count();
    assert!(bats <= 2, "{bats} bats alive");
}
