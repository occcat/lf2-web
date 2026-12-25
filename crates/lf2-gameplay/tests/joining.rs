//! A soldier of a stage who can be won over gets up on the players' side, and a marker comes up in
//! the very place of the body (`0x0041BC90`), fractions of a pixel included.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const FIGHTER: u32 = 1;
const MARKERS: u32 = 998;
const JOINED: u32 = 6;
const LYING: u32 = 230;
const SOLDIER_SLOT: usize = 20;
const PLACE: [f64; 3] = [900.625, 0.0, 420.375];

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 998 type: 5 file: data\\etc.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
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
              <frame> 0 stand state: 0 wait: 3 next: 0 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 219 crouch state: 15 wait: 90 next: 999 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 230 lying state: 14 wait: 30 next: 219 centerx: 40 centery: 79 <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/etc.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Etc\n<bmp_end>\n\
              <frame> 6 joined state: 9997 wait: 90 next: 1000 centerx: 40 centery: 79 <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

#[test]
fn the_marker_comes_up_where_the_one_who_joins_lies() {
    let db = synthetic_db();
    let file = |id| db.file_idx_by_id(id).expect("known id");
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(&db, 0, FIGHTER, 1, 400, 420, true));
    let soldier = &mut world.pool.slots[SOLDIER_SLOT];
    soldier.reset();
    (soldier.file_idx, soldier.team) = (file(FIGHTER), 5);
    (soldier.hp, soldier.join_hp) = (0, 80);
    (soldier.frame_id1, soldier.frame_id2, soldier.frame_id4) = (LYING, LYING, LYING);
    [soldier.x_position, soldier.y_position, soldier.z_position] = PLACE;
    [soldier.x, soldier.y, soldier.z] = PLACE.map(|at| at as i32);
    world.pool.exists[SOLDIER_SLOT] = true;

    let marker = (0..60).find_map(|_| {
        world.step_frame(&db, &FrameInput::default());
        let pool = &world.pool;
        (50..pool.exists.len())
            .find(|&slot| pool.exists[slot] && pool.slots[slot].file_idx == file(MARKERS))
            .map(|slot| pool.slots[slot])
    });
    let soldier = &world.pool.slots[SOLDIER_SLOT];
    assert_eq!((soldier.team, soldier.hp), (1, 80), "won over");
    let marker = marker.expect("a marker");
    assert_eq!(marker.frame_id1, JOINED);
    let place = [marker.x_position, marker.y_position, marker.z_position];
    assert_eq!(place, PLACE);
}
