//! Clones outlive their master. The original keeps the master of an object (`+0x2f4`) for the MP a
//! clone gets back, for transformations and for the scores, but never looks at whether the master
//! still stands. It does not leave clones out either when it counts who is left (`0x0041BC90`).
//!
//! In NTSD they fall with their master here, or they would fill the arena.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const FIGHTER: u32 = 1;
/// The same fighter under the number of Naruto.
const NARUTO: u32 = 2;
/// An object that brings a fighter on as soon as it is there itself.
const WIND: u32 = 200;
const MASTER: usize = 0;
const OPPONENT: usize = 1;
const CLONE: usize = 60;

fn db(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 2 type: 0 file: data\\fighter.dat\n\
          id: 200 type: 3 file: data\\wind.dat\n<object_end>\n\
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
              <frame> 0 standing pic: 0 state: 0 wait: 3 next: 999 centerx: 40 centery: 79 \
              <frame_end>\n\
              <frame> 230 lying pic: 0 state: 14 wait: 30 next: 230 centerx: 40 centery: 79 \
              <frame_end>\n\
              <frame> 300 move pic: 0 state: 15 wait: 9 next: 301 centerx: 40 centery: 79 \
              <frame_end>\n\
              <frame> 301 move pic: 0 state: 3 wait: 9 next: 999 centerx: 40 centery: 79 \
              <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/wind.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Wind\n<bmp_end>\n\
              <frame> 0 wind pic: 0 state: 3000 wait: 0 next: 1 centerx: 40 centery: 79 \
              <frame_end>\n\
              <frame> 1 wind pic: 0 state: 3000 wait: 0 next: 2 centerx: 40 centery: 79 \
              opoint: kind: 1 x: 40 y: 79 action: 0 dvx: 0 dvy: 0 oid: 1 facing: 0 opoint_end: \
              <frame_end>\n\
              <frame> 2 wind pic: 0 state: 3000 wait: 0 next: 2 centerx: 40 centery: 79 \
              <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A fighter who has fallen, a clone of theirs, and an opponent, all far apart.
fn after_the_master_fell(db: &AssetDb, mode: GameMode) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = mode;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, MASTER, FIGHTER, 1, 400, 420, true));
    assert!(world.spawn_fighter(db, OPPONENT, FIGHTER, 2, 2000, 420, true));
    let master = &mut world.pool.slots[MASTER];
    (master.hp, master.dark_hp, master.frame_id1) = (0, 0, 230);
    let (file_idx, births) = (master.file_idx, master.births);
    let clone = &mut world.pool.slots[CLONE];
    (clone.file_idx, clone.team) = (file_idx, 1);
    (clone.clone, clone.master_births) = (MASTER as i32, births);
    (clone.hp, clone.dark_hp, clone.max_hp) = (10, 10, 10);
    (clone.x, clone.z) = (1200, 420);
    (clone.x_position, clone.z_position) = (1200.0, 420.0);
    world.pool.exists[CLONE] = true;
    world
}

fn run(world: &mut WorldState, db: &AssetDb, ticks: u32) {
    for _ in 0..ticks {
        world.step_frame(db, &FrameInput::default());
    }
}

#[test]
fn a_clone_outlives_its_master_except_in_ntsd() {
    for edition in Edition::ALL {
        let db = db(edition);
        for mode in [GameMode::Vs, GameMode::Stage] {
            let mut world = after_the_master_fell(&db, mode);
            run(&mut world, &db, 5);
            let hp = if edition == Edition::Ntsd { 0 } else { 10 };
            assert_eq!(world.pool.slots[CLONE].hp, hp, "{edition:?} {mode:?}");
        }
    }
}

#[test]
fn clones_in_ntsd_stay_until_their_master_falls_or_leaves() {
    let db = db(Edition::Ntsd);
    let hp_after = |change: fn(&mut WorldState)| {
        let mut world = after_the_master_fell(&db, GameMode::Vs);
        change(&mut world);
        run(&mut world, &db, 5);
        world.pool.slots[CLONE].hp
    };
    let stands = |world: &mut WorldState| {
        let master = &mut world.pool.slots[MASTER];
        (master.hp, master.dark_hp, master.frame_id1) = (1, 1, 0);
    };
    assert_eq!(hp_after(stands), 10);
    assert_eq!(hp_after(|world| world.pool.exists[MASTER] = false), 0);
    assert_eq!(hp_after(|world| world.pool.slots[CLONE].clone = -1), 10);
}

/// Most of what brings a fighter on in NTSD is gone within a few ticks, often before the clone is
/// looked at again, and the next object takes the lowest free slot.
#[test]
fn whoever_takes_the_slot_of_a_master_is_not_the_master() {
    const RELEASER: usize = 55;
    let db = db(Edition::Ntsd);
    let hp_after = |change: fn(&mut WorldState)| {
        let mut world = after_the_master_fell(&db, GameMode::Vs);
        world.pool.exists[CLONE] = false;
        let wind = &mut world.pool.slots[RELEASER];
        wind.reset();
        (wind.file_idx, wind.team) = (db.file_by_id(WIND).unwrap().0, 1);
        (wind.x, wind.z) = (1200, 420);
        (wind.x_position, wind.z_position) = (1200.0, 420.0);
        world.pool.exists[RELEASER] = true;
        run(&mut world, &db, 5);
        let mut brought = (50..400).filter(|&slot| slot != RELEASER && world.pool.exists[slot]);
        let clone = brought.next().expect("the wind brings somebody on");
        assert_eq!(brought.next(), None);
        assert_eq!(world.pool.slots[clone].clone, RELEASER as i32);
        assert!(world.pool.slots[clone].hp > 0);
        change(&mut world);
        run(&mut world, &db, 5);
        world.pool.slots[clone].hp
    };
    assert!(hp_after(|_| ()) > 0, "the wind is still there");
    assert_eq!(hp_after(|world| world.pool.exists[RELEASER] = false), 0);
    let another_wind = |world: &mut WorldState| {
        let slot = &mut world.pool.slots[RELEASER];
        let before = *slot;
        slot.reset();
        (slot.file_idx, slot.team, slot.frame_id1) = (before.file_idx, before.team, 2);
        (slot.x_position, slot.z_position) = (before.x_position, before.z_position);
    };
    assert_eq!(hp_after(another_wind), 0);
}

/// The wind that brings Naruto on is gone long before the end of the move he comes on with.
#[test]
fn naruto_ends_his_move_when_what_brought_him_has_left() {
    let db = db(Edition::Ntsd);
    let hp_after = |id: u32, master_left: bool, ticks: u32| {
        let mut world = after_the_master_fell(&db, GameMode::Vs);
        world.pool.exists[MASTER] = !master_left;
        let clone = &mut world.pool.slots[CLONE];
        (clone.file_idx, clone.frame_id1) = (db.file_by_id(id).unwrap().0, 300);
        run(&mut world, &db, ticks);
        world.pool.slots[CLONE].hp
    };
    assert_eq!(hp_after(NARUTO, true, 18), 10);
    assert_eq!(hp_after(NARUTO, true, 25), 0);
    assert_eq!(hp_after(NARUTO, false, 2), 0, "a master who has fallen");
    assert_eq!(hp_after(FIGHTER, true, 2), 0);
}

#[test]
fn a_match_lasts_until_the_clones_have_fallen_too() {
    let db = db(Edition::Vanilla);
    let mut world = after_the_master_fell(&db, GameMode::Vs);
    run(&mut world, &db, 5);
    assert_eq!((world.round_counter, world.winning_team), (0, -1));
    let clone = &mut world.pool.slots[CLONE];
    (clone.hp, clone.dark_hp) = (0, 0);
    run(&mut world, &db, 5);
    assert_eq!((world.round_counter, world.winning_team), (5, 2));
}
