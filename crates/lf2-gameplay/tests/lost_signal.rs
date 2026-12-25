//! A fighter does not wait for good for a signal that never comes (`LOST_SIGNAL_TICKS`).

use lf2_core::{Edition, GameMode, MemoryVfs, TYPE_CHARACTER};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState, LOST_SIGNAL_TICKS};
use lf2_testkit::dist::DistDir;

const FIGHTER: u32 = 1;
const STANDING: u32 = 0;
/// Shaped like NTSD's Tsukuyomi: an attack far up looks for the signal and leads to `HEARD`.
const WAITING: u32 = 152;
const HEARD: u32 = 153;
const SIGNAL: u32 = 387;
/// Goes on for good as well, but somebody can strike it.
const WITH_BODY: u32 = 300;
/// Kate times scenes with frames like this one. It waits for nothing.
const SCENE: u32 = 329;
/// The body that hears nothing leads to another frame by itself.
const PASSING: u32 = 340;

const FAR_UP: &str =
    "itr: kind: 8 x: -9999 y: -2222334 w: 99999 h: 500 zwidth: 99999 dvx: 153 itr_end:";
const BODY: &str = "bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:";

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
    let mut fighter = String::from("<bmp_begin>\nname: Fighter\n<bmp_end>\n");
    for (frame, state, wait, next, parts) in [
        (STANDING, 0, 3, STANDING, BODY.to_string()),
        (WAITING, 15, 1, WAITING, FAR_UP.to_string()),
        (HEARD, 14, 200, 999, String::new()),
        (
            SIGNAL,
            15,
            2,
            1000,
            "bdy: kind: 0 x: 0 y: -2222334 w: 100 h: 10 bdy_end:".to_string(),
        ),
        (WITH_BODY, 15, 1, WITH_BODY, format!("{FAR_UP} {BODY}")),
        (SCENE, 3, 1, SCENE, String::new()),
        (PASSING, 15, 200, STANDING, FAR_UP.to_string()),
    ] {
        fighter.push_str(&format!(
            "<frame> {frame} pose pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 39 centery: 79 {parts} <frame_end>\n"
        ));
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A fighter in slot 0 who has just come to `frame`.
fn in_frame(db: &AssetDb, id: u32, frame: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    let mut arena = db.backgrounds[0].clone();
    (arena.width, arena.zboundary_min, arena.zboundary_max) = (2400, 300, 500);
    world.set_background(&arena, 0);
    assert!(world.spawn_fighter(db, 0, id, 1, 400, 420, true));
    world.pool.slots[0].frame_id1 = frame;
    world
}

fn run(world: &mut WorldState, db: &AssetDb, ticks: u16) {
    for _ in 0..ticks {
        world.step_frame(db, &FrameInput::default());
    }
}

/// The object that ends the wait, as the crow puts it into the world.
fn send_signal(world: &mut WorldState, db: &AssetDb) {
    let slot = world.pool.find_free_slot(50).expect("free slot").as_usize();
    let signal = &mut world.pool.slots[slot];
    signal.reset();
    signal.file_idx = db.file_idx_by_id(FIGHTER).expect("known id");
    (signal.team, signal.frame_id1) = (1, SIGNAL);
    (signal.x, signal.z) = (400, 420);
    (signal.x_position, signal.z_position) = (400.0, 420.0);
    world.pool.exists[slot] = true;
}

#[test]
fn a_fighter_whose_signal_never_comes_stands_up() {
    let db = synthetic_db();
    let mut world = in_frame(&db, FIGHTER, WAITING);
    run(&mut world, &db, LOST_SIGNAL_TICKS - 1);
    assert_eq!(world.pool.slots[0].frame_id1, WAITING);
    run(&mut world, &db, 1);
    assert_eq!(world.pool.slots[0].frame_id1, STANDING);
}

#[test]
fn a_signal_in_time_is_heard_and_the_next_wait_is_as_long() {
    let db = synthetic_db();
    let mut world = in_frame(&db, FIGHTER, WAITING);
    run(&mut world, &db, LOST_SIGNAL_TICKS - 5);
    send_signal(&mut world, &db);
    run(&mut world, &db, 2);
    assert_eq!(world.pool.slots[0].frame_id1, HEARD);

    // By now the signal has gone.
    run(&mut world, &db, 10);
    world.pool.slots[0].frame_id1 = WAITING;
    run(&mut world, &db, LOST_SIGNAL_TICKS - 1);
    assert_eq!(world.pool.slots[0].frame_id1, WAITING);
}

#[test]
fn other_frames_that_go_on_are_left_alone() {
    let db = synthetic_db();
    for frame in [WITH_BODY, SCENE, PASSING] {
        let mut world = in_frame(&db, FIGHTER, frame);
        run(&mut world, &db, 3 * LOST_SIGNAL_TICKS);
        assert_eq!(world.pool.slots[0].frame_id1, frame);
    }
}

const ITACHI: u32 = 9;
/// Itachi holds somebody. Jump begins Tsukuyomi from here.
const HOLDING: u32 = 121;
const TSUKUYOMI: u32 = 150;
const CAUGHT: u32 = 131;
const FALLING: u32 = 180;

/// Tsukuyomi on a fighter who is struck free after `free` ticks, or not at all. Returns how long
/// Itachi waits in frame 152 and the frame that follows.
fn tsukuyomi(db: &AssetDb, free: Option<u32>) -> (u32, u32) {
    let mut world = in_frame(db, ITACHI, HOLDING);
    assert!(world.spawn_fighter(db, 1, FIGHTER, 2, 440, 420, true));
    let [itachi, victim] = [0, 1].map(|slot| world.pool.slots[slot].z);
    assert_eq!(itachi, victim);
    world.pool.slots[0].facing = 0;
    (
        world.pool.slots[0].cpoint_catcher,
        world.pool.slots[0].cpoint_hold_timer,
    ) = (1, 300);
    (
        world.pool.slots[1].cpoint_caught,
        world.pool.slots[1].frame_id1,
    ) = (0, CAUGHT);
    run(&mut world, db, 1);
    world.pool.slots[0].frame_id1 = TSUKUYOMI;
    let mut waited = 0;
    for tick in 0..400 {
        if free == Some(tick) {
            world.pool.slots[1].frame_id1 = FALLING;
        }
        run(&mut world, db, 1);
        match world.pool.slots[0].frame_id1 {
            WAITING => waited += 1,
            frame if waited > 0 => return (waited, frame),
            _ => {}
        }
    }
    (waited, WAITING)
}

/// Run via: `cargo test -p lf2-gameplay --release --test lost_signal -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn itachi_stands_up_when_his_victim_is_struck_free() {
    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    let (waited, next) = tsukuyomi(&db, None);
    assert!(
        waited < 10 && next == HEARD,
        "undisturbed: {waited}, {next}"
    );
    let cut_short = (0..12).map(|tick| tsukuyomi(&db, Some(tick)));
    let lost = cut_short.filter(|&(waited, _)| waited >= 10);
    let lost: Vec<_> = lost.collect();
    assert!(!lost.is_empty(), "the signal always came");
    for (waited, next) in lost {
        assert_eq!((waited, next), (u32::from(LOST_SIGNAL_TICKS), STANDING));
    }
}

/// Everybody else who stays in a frame without a body has another reason to.
#[test]
#[ignore = "needs the real game data in dist/"]
fn only_itachi_waits_for_a_signal() {
    let dist = DistDir::locate();
    let mut found = Vec::new();
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        for file in db.files.iter().filter(|f| f.obj_type == TYPE_CHARACTER) {
            for number in 0..400u32 {
                let Some(frame) = file.frames.get(number as usize) else {
                    continue;
                };
                if number == STANDING || frame.next != number as i32 {
                    continue;
                }
                let mut world = in_frame(&db, file.id, number);
                run(&mut world, &db, LOST_SIGNAL_TICKS - 1);
                let before = world.pool.slots[0].frame_id1;
                run(&mut world, &db, 1);
                let after = world.pool.slots[0].frame_id1;
                if before == number && after == STANDING {
                    found.push((edition, file.id, number));
                }
            }
        }
    }
    assert_eq!(found, [(Edition::Ntsd, ITACHI, WAITING)]);
}
