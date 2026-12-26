//! A new object has no past. The original clears its "previous frame" fields (`0x004061D0`) and the
//! `opoint` in `0x0041BC90` only writes the current one, so the object starts out as if it came from
//! frame 0: it was not burning a tick ago, and being on frame 0 is no change of frame. A fighter
//! released that way, a clone for example, has all of its MP.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{AudioEvent, FrameInput, WorldState};

const FIGHTER: u32 = 1;
const FLAME: u32 = 211;
const CLONE: u32 = 2;
/// Frames of the released object. The first and the last one have a sound.
const IDLE: u32 = 0;
const BURNING: u32 = 50;
const PLAIN: u32 = 60;
const LOUD: u32 = 70;

/// A fighter whose cast releases one object on frame `action`.
fn db(action: u32) -> AssetDb {
    db_releasing(FLAME, action)
}

fn db_releasing(id: u32, action: u32) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
id: 2   type: 0 file: data\clone.dat
id: 211 type: 3 file: data\flame.dat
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
            format!(
                "<bmp_begin>\nname: Fighter\n<bmp_end>\n\
                 <frame> 0 standing pic: 0 state: 0 wait: 3 next: 999 centerx: 40 centery: 79 \
                 <frame_end>\n\
                 <frame> 59 windup pic: 1 state: 3 wait: 0 next: 60 centerx: 40 centery: 79 \
                 <frame_end>\n\
                 <frame> 60 cast pic: 1 state: 3 wait: 90 next: 999 centerx: 40 centery: 79 \
                 opoint: kind: 1 x: 40 y: 40 action: {action} dvx: 0 dvy: 0 oid: {id} facing: 0 \
                 opoint_end: <frame_end>\n"
            )
            .as_bytes(),
        ),
    );
    let frame = |number: u32, state: u32, wait: u32, next: u32, sound: &str| {
        format!(
            "<frame> {number} flame pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 40 {sound} <frame_end>\n"
        )
    };
    vfs.write_file(
        "data/flame.dat",
        encrypt_dat(
            format!(
                "<bmp_begin>\nname: Flame\n<bmp_end>\n{}{}{}{}{}",
                frame(IDLE, 3005, 1, 1, "sound: data\\001.wav"),
                frame(1, 3005, 1, 999, ""),
                frame(BURNING, 18, 90, 1000, ""),
                frame(PLAIN, 3005, 90, 1000, ""),
                frame(LOUD, 3005, 90, 1000, "sound: data\\002.wav"),
            )
            .as_bytes(),
        ),
    );
    vfs.write_file(
        "data/clone.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Clone\n<bmp_end>\n\
              <frame> 0 standing pic: 0 state: 0 wait: 3 next: 999 centerx: 40 centery: 79 \
              <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A match in which someone is about to cast.
fn about_to_cast(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 400, 420, true));
    let fighter = &mut world.pool.slots[0];
    (fighter.frame_id1, fighter.frame_id4) = (59, 59);
    world
}

/// Where the random numbers stand and how many frame sounds start, for six ticks from the one that
/// brings the object out.
fn from_release(action: u32) -> Vec<((u32, u32), usize)> {
    let db = db(action);
    let flame = db.file_idx_by_id(FLAME).expect("known id");
    let mut world = about_to_cast(&db);
    let mut ticks = Vec::new();
    while ticks.len() < 6 {
        world.step_frame(&db, &FrameInput::default());
        let sounds = world
            .audio_events
            .iter()
            .filter(|event| matches!(event, AudioEvent::ItemSound { .. }))
            .count();
        let released = (50..world.pool.exists.len())
            .any(|i| world.pool.exists[i] && world.pool.slots[i].file_idx == flame);
        if released {
            ticks.push(((world.rng.index_i(), world.rng.index_j()), sounds));
        }
        assert!(released || world.tick_count < 10, "nothing released");
    }
    ticks
}

/// A burning object draws a number each tick to decide on a puff of smoke, if it was burning a tick
/// ago. Drawing one too early shifts every random number of the rest of the match.
#[test]
fn an_object_released_on_fire_does_not_smoke_at_once() {
    let numbers = |action| from_release(action).into_iter().map(|(at, _)| at);
    let same: Vec<_> = numbers(BURNING)
        .zip(numbers(PLAIN))
        .map(|(burning, plain)| burning == plain)
        .collect();
    assert_eq!(same, [true, false, false, false, false, false]);
}

/// A frame sounds when it is entered. An object released on frame 0 is there from the start and stays
/// silent until it comes back to that frame.
#[test]
fn an_object_released_on_frame_zero_makes_no_sound() {
    let sounds = |action| -> Vec<_> { from_release(action).into_iter().map(|(_, n)| n).collect() };
    assert_eq!(sounds(IDLE), [0, 0, 0, 1, 0, 0]);
    assert_eq!(sounds(LOUD), [1, 0, 0, 0, 0, 0]);
    assert_eq!(sounds(PLAIN), [0; 6]);
}

#[test]
fn a_released_fighter_has_all_of_its_mp() {
    let db = db_releasing(CLONE, 0);
    let clone = db.file_idx_by_id(CLONE).expect("known id");
    let mut world = about_to_cast(&db);
    let released = (0..10).find_map(|_| {
        world.step_frame(&db, &FrameInput::default());
        (50..world.pool.exists.len())
            .find(|&i| world.pool.exists[i] && world.pool.slots[i].file_idx == clone)
    });
    let clone = &world.pool.slots[released.expect("a clone")];
    assert_eq!((clone.hp, clone.mp), (500, 500));
}
