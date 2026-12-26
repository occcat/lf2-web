//! Attacks with a negative `fall:`, poison for the most part (`0x0042E100`). It is added like any
//! other: someone steady is hurt without a stagger and takes more to be knocked down afterwards,
//! someone who already staggers does so again, and whoever is frozen is knocked out of the ice.

use lf2_core::{Edition, GameMode, MemoryVfs, STATE_FALLING, STATE_ICE};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, Object, WorldState};

const POISON: u32 = 200;
const STAND: u32 = 0;
const FROZEN: u32 = 200;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 200 type: 3 file: data\\poison.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let frames: String = [
        (STAND, 0),
        (180, STATE_FALLING),
        (186, STATE_FALLING),
        (FROZEN, STATE_ICE),
        (220, 11),
        (222, 11),
        (224, 11),
        (226, 16),
    ]
    .map(|(id, state)| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: 90 next: 0 centerx: 40 centery: 79 \
             bdy: kind: 0 x: 10 y: 10 w: 60 h: 65 bdy_end: <frame_end>\n"
        )
    })
    .concat();
    let fighter = format!("<bmp_begin>\nname: Fighter\n<bmp_end>\n{frames}");
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    vfs.write_file(
        "data/poison.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Poison\n<bmp_end>\n\
              <frame> 0 cloud pic: 0 state: 3003 wait: 90 next: 0 centerx: 40 centery: 79 \
              itr: kind: 0 x: 10 y: 10 w: 60 h: 65 fall: -5 vrest: 30 injury: 12 itr_end: \
              <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// Someone in `frame` whose `fall` is at `fall`, right after a cloud of poison has reached them.
fn poisoned(frame: u32, fall: i32) -> Object {
    let db = synthetic_db();
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(&db, 0, 1, 1, 600, 400, true));
    assert!(world.spawn_fighter(&db, 1, POISON, 2, 600, 400, true));
    let victim = &mut world.pool.slots[0];
    (victim.frame_id1, victim.fall) = (frame, fall);
    // Collisions go by the frame of a tick ago.
    (victim.frame_id2, victim.frame_id3, victim.frame_id4) = (frame, frame, frame);
    world.step_frame(&db, &FrameInput::default());
    assert_eq!(world.pool.slots[0].hp, 500 - 12);
    world.pool.slots[0]
}

#[test]
fn someone_steady_takes_more_to_be_knocked_down_afterwards() {
    let victim = poisoned(STAND, 0);
    assert_eq!((victim.frame_id1, victim.fall), (STAND, -5));
}

#[test]
fn someone_who_staggers_does_so_again() {
    let victim = poisoned(STAND, 18);
    assert_eq!((victim.frame_id1, victim.fall), (220, 20));
    let victim = poisoned(STAND, 50);
    assert_eq!((victim.frame_id1, victim.fall), (226, 60));
}

#[test]
fn someone_frozen_is_knocked_out_of_the_ice() {
    let victim = poisoned(FROZEN, 0);
    assert_eq!((victim.frame_id1, victim.fall), (186, 0));
}
