//! Weapons that fall from the sky come down where players can reach them.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};
use std::ops::RangeInclusive;

const WIDTH: i32 = 2400;
const BOUND: i32 = 900;

/// A stick, milk and beer, which look the same.
fn synthetic_db(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 100 type: 1 file: data\\stick.dat\n\
          id: 122 type: 6 file: data\\stick.dat\nid: 123 type: 6 file: data\\stick.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    let stick = "<bmp_begin>\nname: stick\nweapon_hp: 200\n<bmp_end>\n\
                 <frame> 0 f pic: 0 state: 1000 wait: 3 next: 0 centerx: 24 centery: 24 <frame_end>\n";
    vfs.write_file("data/stick.dat", encrypt_dat(stick.as_bytes()));
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// x and z of the first 60 weapons.
fn places(edition: Edition, bound: i32) -> Vec<[i32; 2]> {
    let db = synthetic_db(edition);
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    let mut places = Vec::new();
    while places.len() < 60 {
        world.stage_player_x_bound = bound;
        world.step_frame(&db, &FrameInput::default());
        for slot in 50..60 {
            if std::mem::take(&mut world.pool.exists[slot]) {
                let weapon = &world.pool.slots[slot];
                places.push([weapon.x, weapon.z]);
            }
        }
    }
    places
}

/// The lowest and the highest x and z of them.
fn drops(bound: i32) -> [RangeInclusive<i32>; 2] {
    let places = places(Edition::Vanilla, bound);
    [0, 1].map(|axis| {
        let of = || places.iter().map(|place| place[axis]);
        of().min().unwrap()..=of().max().unwrap()
    })
}

#[test]
fn weapons_stay_within_the_bound_of_the_stage() {
    // The spread reaches from 30 to 30 before the end, in 30 cells of the same size.
    let [x, z] = drops(BOUND);
    assert!(*x.start() >= 30 && *x.end() < BOUND - 30, "{x:?}");
    assert!(*x.end() > BOUND / 2, "they use all of it: {x:?}");
    assert!(*z.start() >= 380 && *z.end() < 500, "{z:?}");
}

#[test]
fn weapons_use_the_whole_scene_without_a_bound() {
    let [x, _] = drops(0);
    assert!(*x.end() > WIDTH - 600 && *x.end() < WIDTH - 30, "{x:?}");
}

/// In stage mode nobody gets milk or beer, and the original draws a number for each all the same.
#[test]
fn milk_and_beer_take_their_random_numbers_in_every_edition() {
    let [vanilla, ntsd] = [Edition::Vanilla, Edition::Ntsd].map(|edition| places(edition, BOUND));
    assert_eq!(vanilla, ntsd);
}
