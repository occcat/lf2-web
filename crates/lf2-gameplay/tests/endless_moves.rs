//! A computer knows the key that ends a move of Kate's characters which goes on until then.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const BAT: u32 = 56;
const DEEP: u32 = 1;
const PLAYER: usize = 0;
const COMPUTER: usize = 10;
const BEAM: std::ops::RangeInclusive<u32> = 244..=251;
const BEAM_END: u32 = 252;
/// Longer than the 30 ticks that a beam lasts on average by so much that chance plays no part.
const LONG: usize = 1500;

/// Nobody hits anybody here. The beam has the frames of the real one, without its projectiles.
fn synthetic_db(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    let frame = |id: u32, state: u32, wait: u32, next: u32, extra: &str| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} <frame_end>\n"
        )
    };
    let standing = frame(0, 0, 3, 0, "");
    let mut bat = standing.clone();
    for id in BEAM {
        let next = if id == *BEAM.end() {
            *BEAM.start()
        } else {
            id + 1
        };
        bat += &frame(id, 3, 1, next, &format!("hit_d: {BEAM_END}"));
    }
    bat += &frame(BEAM_END, 3, 3000, 999, "");
    let mut list = String::from("<object>\n");
    for (id, name, frames) in [(DEEP, "deep", &standing), (BAT, "bat", &bat)] {
        list += &format!("id: {id} type: 0 file: data\\{name}.dat\n");
        let text = format!("<bmp_begin>\nname: {name}\n<bmp_end>\n{frames}");
        vfs.write_file(&format!("data/{name}.dat"), encrypt_dat(text.as_bytes()));
    }
    list += "<object_end>\n<background>\nid: 0 file: bg\\arena.dat\n<background_end>\n";
    vfs.write_file("data/data.txt", list.into_bytes());
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A player who stands still, and `foe` in `slot` in the middle of the move that starts at `frame`.
fn fight(db: &AssetDb, foe: u32, slot: usize, frame: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, PLAYER, DEEP, 1, 300, 420, true));
    assert!(world.spawn_fighter(db, slot, foe, 2, 700, 420, slot < COMPUTER));
    let foe = &mut world.pool.slots[slot];
    (foe.frame_id1, foe.frame_id2) = (frame, frame);
    world
}

/// The ticks until the object in `slot` leaves the beam.
fn beam_lasts(db: &AssetDb, slot: usize) -> Option<usize> {
    let mut world = fight(db, BAT, slot, *BEAM.start());
    (0..LONG).find(|_| {
        world.step_frame(db, &FrameInput::default());
        !BEAM.contains(&world.pool.slots[slot].frame_id1)
    })
}

#[test]
fn a_computer_ends_the_beam_of_kates_bat() {
    for edition in [Edition::Kate1, Edition::Kate2, Edition::Kate3] {
        let ticks = beam_lasts(&synthetic_db(edition), COMPUTER);
        assert!(ticks.is_some_and(|t| t > 0), "{edition:?} {ticks:?}");
    }
}

#[test]
fn nobody_else_ends_it() {
    // A player has to press the key, and in 2.0a the number belongs to nobody.
    assert_eq!(beam_lasts(&synthetic_db(Edition::Kate3), 1), None);
    assert_eq!(beam_lasts(&synthetic_db(Edition::Vanilla), COMPUTER), None);
}
