//! A victim may have left its caught frame by the time the throw runs. `0x00418C30` throws it all the
//! same. In play that takes a third fighter who knocks the victim away on that very tick.
//!
//! Here `taction` leads straight to a throw frame whose `vaction` is a falling frame. NTSD's object 6
//! has such a pair, 121 and 232, but nothing ever leads to its frame 121.

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, Object, WorldState};

const FIGHTER: u32 = 1;
const STANDING: u32 = 0;
const CAUGHT: u32 = 130;
const HOLD: u32 = 121;
const THROW: u32 = 232;

/// `wait` is that of the throw frame.
fn synthetic_db(wait: u32) -> AssetDb {
    let mut fighter = String::from("<bmp_begin>\nname: Fighter\n<bmp_end>\n");
    let mut frame = |id: u32, state: u32, wait: u32, next: u32, extra: &str| {
        fighter.push_str(&format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} centerx: 39 centery: 78 {extra} <frame_end>\n"
        ));
    };
    frame(0, 0, 3, 0, "");
    frame(1, 0, 3, 0, "");
    frame(
        HOLD,
        9,
        20,
        0,
        "cpoint: kind: 1 x: 80 y: 39 vaction: 130 taction: -232 hurtable: 1 cpoint_end:",
    );
    frame(CAUGHT, 10, 3, 0, "cpoint: kind: 2 x: 40 y: 40 cpoint_end:");
    frame(
        THROW,
        9,
        wait,
        999,
        "cpoint: kind: 1 x: 150 y: 53 vaction: 181 throwvx: 60 throwvy: 30 throwinjury: 30 cpoint_end:",
    );
    for id in 180..192 {
        frame(id, 12, 3, 0, "");
    }
    for id in [230, 231] {
        frame(id, 14, 30, 219, "");
    }
    frame(219, 6, 3, 999, "");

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
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// Slot 0 on its throw frame, one tick after `taction`, and slot 1 already falling.
fn thrown_next(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 550, 420, true));
    assert!(world.spawn_fighter(db, 1, FIGHTER, 2, 612, 420, true));
    let catcher = &mut world.pool.slots[0];
    (catcher.frame_id1, catcher.frame_id4) = (THROW, THROW);
    (catcher.facing, catcher.cpoint_catcher) = (FACING_RIGHT, 1);
    let victim = &mut world.pool.slots[1];
    (victim.frame_id1, victim.frame_id4) = (186, 186);
    (victim.y, victim.y_position) = (-1, -1.0);
    (victim.y_velocity, victim.cpoint_caught) = (-3.0, 0);
    world
}

fn step(world: &mut WorldState, db: &AssetDb) {
    world.step_frame(db, &FrameInput::default());
}

#[test]
fn a_direct_throw_flings_the_victim_and_hurts_it_on_landing() {
    let db = synthetic_db(0);
    let mut world = thrown_next(&db);
    step(&mut world, &db);
    let victim = &world.pool.slots[1];
    assert_eq!((victim.x_velocity, victim.y_velocity), (60.0, 30.0));
    assert_eq!((victim.thrown_injury, victim.hp), (30, 500));
    assert_eq!(
        (victim.cpoint_caught, world.pool.slots[0].cpoint_catcher),
        (-1, -1)
    );

    for _ in 0..40 {
        step(&mut world, &db);
    }
    assert_eq!(world.pool.slots[1].hp, 470, "one landing, one throw injury");
    assert!(world.pool.slots[1].x > 612);
}

#[test]
fn a_victim_no_longer_linked_is_not_thrown() {
    let db = synthetic_db(0);
    let mut world = thrown_next(&db);
    world.pool.slots[1].cpoint_caught = -1;
    for _ in 0..40 {
        step(&mut world, &db);
    }
    assert_eq!(world.pool.slots[1].hp, 500);
    assert_eq!(world.pool.slots[1].x, 612);
    assert_eq!(world.pool.slots[0].cpoint_catcher, -1);
}

/// The whole sequence from the hold, with the throw key pressed. Returns the thrower and the victim.
fn throw_by_key(wait: u32) -> (Object, Object) {
    let db = synthetic_db(wait);
    let mut world = thrown_next(&db);
    let catcher = &mut world.pool.slots[0];
    (catcher.frame_id1, catcher.frame_id4) = (HOLD, HOLD);
    catcher.cpoint_hold_timer = 300;
    let victim = &mut world.pool.slots[1];
    (victim.frame_id1, victim.frame_id4) = (CAUGHT, CAUGHT);
    (victim.y, victim.y_position, victim.y_velocity) = (0, 0.0, 0.0);
    step(&mut world, &db);
    assert_eq!(world.pool.slots[1].frame_id1, CAUGHT, "still held");

    let forward_attack = InputState {
        right: true,
        attack: true,
        ..Default::default()
    };
    let mut input = FrameInput::default();
    input.slot_inputs[0] = Some(forward_attack);
    world.step_frame(&db, &input);
    for _ in 0..40 {
        step(&mut world, &db);
    }
    (world.pool.slots[0], world.pool.slots[1])
}

/// The throw runs a tick after the key, before the frame moves on. The key's own tick counts towards
/// the `wait` of the throw frame (`0x0040D960`), so with `wait: 0` that frame is already over by
/// then: the victim is let go and lands unhurt, as in the original's battle loop.
#[test]
fn the_throw_key_flings_a_held_victim_unless_the_throw_frame_has_no_wait() {
    let (thrower, flung) = throw_by_key(1);
    assert_eq!((flung.hp, flung.x), (470, 339));
    assert!(thrower.frame_id1 <= STANDING + 1);

    let (thrower, dropped) = throw_by_key(0);
    assert_eq!((dropped.hp, dropped.x), (500, 590));
    assert!(thrower.frame_id1 <= STANDING + 1);
}
