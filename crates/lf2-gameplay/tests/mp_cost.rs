//! What a move costs while it lasts. The original asks for one thing only, whether MP is unlimited
//! (F6, `0x0044D034` in `0x0040D960`), so the end of a round changes nothing.

use lf2_core::{Edition, GameMode, MemoryVfs, TYPE_CHARACTER};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, WorldState};
use lf2_testkit::dist::DistDir;

const START: u32 = 254;
/// Costs 5 MP each time it is entered. The key against the direction of the run ends it.
const RUN: u32 = 255;
const STOP: u32 = 70;
/// Costs 5 MP too, but whoever has none turns around (`TURN`) and is back at once.
const CIRCLE: u32 = 320;
const TURN: u32 = 319;
/// The attack key leads here from both runs, for free.
const OUT: u32 = 310;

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
    let frame = |id: u32, state: u32, wait: u32, next: i32, extra: &str| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} <frame_end>\n"
        )
    };
    let frames = [
        frame(0, 0, 3, 0, ""),
        frame(START, 3, 0, RUN as i32, ""),
        frame(
            RUN,
            3,
            0,
            RUN as i32,
            &format!("mp: -5 hit_d: {STOP} hit_a: {OUT}"),
        ),
        frame(STOP, 3, 90, 999, ""),
        frame(
            CIRCLE,
            3,
            0,
            CIRCLE as i32,
            &format!("mp: -5 hit_d: {TURN} hit_a: {OUT}"),
        ),
        frame(TURN, 3, 0, -(CIRCLE as i32), ""),
        frame(OUT, 3, 90, 999, ""),
    ]
    .concat();
    let dat = format!("<bmp_begin>\nname: Fighter\n<bmp_end>\n{frames}");
    vfs.write_file("data/fighter.dat", encrypt_dat(dat.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn runner(db: &AssetDb) -> WorldState {
    fighter(db, 1, START)
}

fn fighter(db: &AssetDb, id: u32, frame: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, id, 1, 600, 400, true));
    world.pool.slots[0].frame_id1 = frame;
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

/// Somebody in `frame` with `mp`, who presses attack over and over, or nothing. The frames seen in
/// the next 200 ticks.
fn frames_seen(frame: u32, mp: i32, presses: bool) -> Vec<u32> {
    frames_seen_of(&synthetic_db(), 1, frame, mp, presses)
}

fn frames_seen_of(db: &AssetDb, id: u32, frame: u32, mp: i32, presses: bool) -> Vec<u32> {
    let mut world = fighter(db, id, frame);
    world.pool.slots[0].mp = mp;
    (0..200)
        .map(|tick| {
            let mut input = FrameInput::default();
            input.slot_inputs[0] = Some(InputState {
                attack: presses && tick % 4 < 2,
                ..Default::default()
            });
            world.step_frame(db, &input);
            world.pool.slots[0].frame_id1
        })
        .collect()
}

/// In the original no key works while MP is owed, not even for a frame that costs nothing.
#[test]
fn whoever_owes_mp_cannot_leave_a_run_with_a_key() {
    assert!(frames_seen(RUN, 100, true).contains(&OUT));
    let seen = frames_seen(RUN, -3, true);
    assert!(!seen.contains(&OUT) && seen.contains(&STOP), "{seen:?}");
}

/// NTSD's Kiba (12) would run as a dog for the rest of the match. The original lets him.
#[test]
fn a_run_that_leads_back_into_itself_can_be_left_while_mp_is_owed() {
    let seen = frames_seen(CIRCLE, 0, false);
    assert!(
        seen.iter().all(|frame| [CIRCLE, TURN].contains(frame)),
        "nothing else ends it: {seen:?}"
    );
    assert!(frames_seen(CIRCLE, 0, true).contains(&OUT));
    assert!(frames_seen(CIRCLE, -10, true).contains(&OUT));
}

/// Run via: `cargo test -p lf2-gameplay --release --test mp_cost -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn only_kiba_runs_in_circles_without_mp() {
    let dist = DistDir::locate();
    let mut found = Vec::new();
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        for file in db.files.iter().filter(|f| f.obj_type == TYPE_CHARACTER) {
            for number in 0..400u32 {
                let get = |id: u32| file.frames.get(id as usize);
                let way_out = get(number).filter(|f| f.mp < 0).and_then(|f| get(f.hit_d));
                if way_out.is_some_and(|out| out.next.unsigned_abs() == number) {
                    found.push((edition, file.id, number));
                }
            }
        }
    }
    assert_eq!(found, [(Edition::Ntsd, 12, 320)]);
    let db = dist.load_edition_db(Edition::Ntsd);
    // The attack key leads to a bite (310), and jumping (315) from there out of the run.
    assert!(!frames_seen_of(&db, 12, 320, 0, false).contains(&310));
    assert!(frames_seen_of(&db, 12, 320, 0, true).contains(&310));
}
