//! Moves that end next to someone else, 120 pixels away from an opponent and 60 from a teammate
//! (`0x00403270`). Near the edge of the scene that is outside of it, and the tick ends with whoever
//! moved at the very edge.

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_LEFT, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const TO_OPPONENT: u32 = 270;
const TO_TEAMMATE: u32 = 275;
const WIDTH: i32 = 2400;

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
        encrypt_dat(format!("name: Arena\nwidth: {WIDTH}\nzboundary: 350 500\n").as_bytes()),
    );
    vfs.write_file(
        "data/fighter.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Fighter\n<bmp_end>\n\
              <frame> 0 stand state: 0 wait: 3 next: 0 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 270 away state: 400 wait: 1 next: 999 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 275 away state: 401 wait: 1 next: 999 centerx: 40 centery: 79 <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// Where someone stands after `frame`, with the one they go to at `x`.
fn next_to(x: i32, frame: u32, facing: u8) -> i32 {
    let db = synthetic_db();
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    let team = if frame == TO_TEAMMATE { 1 } else { 2 };
    assert!(world.spawn_fighter(&db, 0, 1, 1, 1000, 400, true));
    assert!(world.spawn_fighter(&db, 1, 1, team, x, 450, true));
    let fighter = &mut world.pool.slots[0];
    (fighter.frame_id1, fighter.facing) = (frame, facing);
    // Every other tick only.
    for _ in 0..2 {
        world.step_frame(&db, &FrameInput::default());
    }
    let fighter = &world.pool.slots[0];
    assert_eq!(fighter.z, 451, "right in front of them");
    fighter.x
}

#[test]
fn they_end_behind_someone_in_the_open() {
    assert_eq!(next_to(1500, TO_OPPONENT, FACING_RIGHT), 1500 - 120);
    assert_eq!(next_to(1500, TO_OPPONENT, FACING_LEFT), 1500 + 120);
    assert_eq!(next_to(1500, TO_TEAMMATE, FACING_RIGHT), 1500 - 60);
    assert_eq!(next_to(1500, TO_TEAMMATE, FACING_LEFT), 1500 + 60);
}

#[test]
fn next_to_someone_at_the_edge_they_end_at_the_very_edge() {
    assert_eq!(next_to(50, TO_OPPONENT, FACING_RIGHT), 0);
    assert_eq!(next_to(WIDTH - 50, TO_OPPONENT, FACING_LEFT), WIDTH);
    assert_eq!(next_to(50, TO_TEAMMATE, FACING_RIGHT), 0);
    assert_eq!(next_to(WIDTH - 50, TO_TEAMMATE, FACING_LEFT), WIDTH);
}
