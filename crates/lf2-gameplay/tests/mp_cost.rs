//! What a move costs while it lasts. The original asks for one thing only, whether MP is unlimited
//! (F6, `0x0044D034` in `0x0040D960`), so the end of a round changes nothing.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, WorldState};

const START: u32 = 254;
/// Costs 5 MP each time it is entered. The key against the direction of the run ends it.
const RUN: u32 = 255;
const STOP: u32 = 70;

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
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let frame = |id: u32, state: u32, wait: u32, next: u32, extra: &str| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} <frame_end>\n"
        )
    };
    let frames = [
        frame(0, 0, 3, 0, ""),
        frame(START, 3, 0, RUN, ""),
        frame(RUN, 3, 0, RUN, &format!("mp: -5 hit_d: {STOP}")),
        frame(STOP, 3, 90, 999, ""),
    ]
    .concat();
    let dat = format!("<bmp_begin>\nname: Fighter\n<bmp_end>\n{frames}");
    vfs.write_file("data/fighter.dat", encrypt_dat(dat.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn runner(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, 1, 1, 600, 400, true));
    world.pool.slots[0].frame_id1 = START;
    world
}

/// MP spent in four ticks of the run and the frame it leads to.
fn run(unlimited_mp: bool, round_counter: i32, turn_back: bool) -> (u32, u32) {
    let db = synthetic_db();
    let mut world = runner(&db);
    world.unlimited_mp = unlimited_mp;
    let mut input = FrameInput::default();
    input.slot_inputs[0] = Some(InputState {
        left: turn_back,
        ..Default::default()
    });
    for _ in 0..4 {
        world.round_counter = round_counter;
        world.step_frame(&db, &input);
    }
    let fighter = &world.pool.slots[0];
    (fighter.mp_used, fighter.frame_id1)
}

#[test]
fn a_run_costs_mp_until_f6_makes_it_free() {
    let paid = run(false, 0, false);
    assert!(paid.0 >= 15 && paid.1 == RUN, "{paid:?}");
    assert_eq!(run(false, 20, false), paid, "after the round");
    assert_eq!(run(true, 0, false), (0, RUN), "unlimited MP");
}

#[test]
fn the_key_backwards_ends_a_run_that_costs_mp() {
    assert_eq!(run(false, 0, true).1, STOP);
    assert_eq!(run(false, 20, true).1, STOP, "after the round");
    assert_eq!(run(true, 0, true).1, RUN, "unlimited MP");
}

/// The original compares with the cost as the data write it, -5, and so lets the MP go below zero.
#[test]
fn a_run_goes_on_until_it_owes_more_than_a_step_costs() {
    let db = synthetic_db();
    let mut world = runner(&db);
    // MP does not come back while someone is hidden, which keeps the sums plain.
    world.pool.slots[0].mp = 8;
    world.pool.slots[0].blink_time = -1000;
    let steps: Vec<_> = std::iter::repeat_with(|| {
        world.step_frame(&db, &FrameInput::default());
        (world.pool.slots[0].mp, world.pool.slots[0].frame_id1)
    })
    .take(4)
    .collect();
    assert_eq!(steps, [(3, RUN), (-2, RUN), (-7, RUN), (-7, STOP)]);
}
