//! What a move releases starts out with a speed of 0.1 in every direction that the move does not set,
//! and with 0.1 in what the hits of its first tick add up to (`0x004061D0`). Weapons that fall from
//! the sky and those who start the match are at rest instead.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, Object, WorldState};

const FIGHTER: u32 = 1;
const STICK: u32 = 100;
/// Julian's ball. Something with `hit_Fa: 13` turns into one.
const BALL: u32 = 228;
const SEED: u32 = 300;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 100 type: 1 file: data\\stick.dat\nid: 228 type: 3 file: data\\ball.dat\n\
          id: 300 type: 3 file: data\\seed.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let mut write = |file: &str, frames: &str| {
        let text = format!("<bmp_begin>\nname: Any\nweapon_hp: 200\n<bmp_end>\n{frames}");
        vfs.write_file(file, encrypt_dat(text.as_bytes()));
    };
    let center = "centerx: 40 centery: 79";
    write(
        "data/fighter.dat",
        &format!(
            "<frame> 0 stand pic: 0 state: 0 wait: 3 next: 0 {center} <frame_end>\n\
             <frame> 59 windup pic: 0 state: 3 wait: 0 next: 60 {center} <frame_end>\n\
             <frame> 60 cast pic: 0 state: 3 wait: 90 next: 0 {center} \
             opoint: kind: 1 x: 40 y: 40 action: 0 dvx: 7 dvy: -2 oid: {BALL} facing: 0 \
             opoint_end: <frame_end>\n"
        ),
    );
    write(
        "data/stick.dat",
        &format!("<frame> 0 fly pic: 0 state: 1000 wait: 3 next: 0 {center} <frame_end>\n"),
    );
    write(
        "data/ball.dat",
        &format!("<frame> 0 fly pic: 0 state: 3000 wait: 90 next: 0 {center} <frame_end>\n"),
    );
    write(
        "data/seed.dat",
        &format!(
            "<frame> 0 fly pic: 0 state: 3000 wait: 90 next: 0 {center} hit_Fa: 13 <frame_end>\n"
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn a_match(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 600, 400, true));
    world
}

fn speed(object: &Object) -> [f64; 3] {
    [object.x_velocity, object.y_velocity, object.z_velocity]
}

/// What the hits of a tick add to.
fn pushes(object: &Object) -> [f64; 3] {
    [object.pic_x_gain, object.y_accl, object.z_accl]
}

/// The first object `id` that is there after a tick.
fn first(world: &mut WorldState, db: &AssetDb, id: u32) -> Object {
    let file = db.file_idx_by_id(id).expect("known id");
    for _ in 0..5000 {
        world.step_frame(db, &FrameInput::default());
        let pool = &world.pool;
        if let Some(slot) = (50..pool.exists.len())
            .find(|&slot| pool.exists[slot] && pool.slots[slot].file_idx == file)
        {
            return pool.slots[slot];
        }
    }
    panic!("no object {id}");
}

#[test]
fn an_object_released_by_a_move_brings_a_little_push_along() {
    let db = synthetic_db();
    let mut world = a_match(&db);
    world.pool.slots[0].frame_id1 = 59;
    let ball = first(&mut world, &db, BALL);
    assert_eq!(pushes(&ball), [0.1; 3]);
    assert_eq!(speed(&ball), [7.0, -2.0, 0.0], "set by the move");
}

#[test]
fn a_ball_that_julian_scatters_falls_a_little() {
    let db = synthetic_db();
    let mut world = a_match(&db);
    // Only what is not a player's looks at `hit_Fa`.
    assert!(world.spawn_fighter(&db, 1, SEED, 1, 600, 400, false));
    let seed = &mut world.pool.slots[11];
    (seed.y, seed.y_position) = (-60, -60.0);
    seed.x_velocity = 4.0;
    let ball = first(&mut world, &db, BALL);
    let [x, y, _] = speed(&ball);
    assert_eq!((x, y), (4.0, 0.1));
}

#[test]
fn weapons_from_the_sky_and_starting_fighters_are_at_rest() {
    let db = synthetic_db();
    let mut world = a_match(&db);
    assert_eq!(speed(&world.pool.slots[0]), [0.0; 3]);
    assert_eq!(pushes(&world.pool.slots[0]), [0.0; 3]);

    let stick = first(&mut world, &db, STICK);
    assert_eq!((stick.x_velocity, stick.z_velocity), (0.0, 0.0));
    assert_eq!(pushes(&stick), [0.0; 3]);
    let place = (stick.x_position, stick.z_position);
    assert_eq!(place, (f64::from(stick.x), f64::from(stick.z)));
}

/// Drawing between two ticks tells the objects that follow each other in a slot apart by this count.
#[test]
fn whatever_a_move_releases_counts_as_another_object_in_its_slot() {
    let db = synthetic_db();
    let mut world = a_match(&db);
    let births = [(); 2].map(|()| {
        world.pool.slots[0].frame_id1 = 59;
        let ball = first(&mut world, &db, BALL);
        world.pool.exists[50..].fill(false);
        ball.births
    });
    assert_eq!(births, [1, 2]);
}
