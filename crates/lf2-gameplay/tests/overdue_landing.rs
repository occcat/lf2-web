//! Whoever is already on the ground must not wait for a landing for good, see
//! `OVERDUE_LANDING_TICKS`.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, WorldState, OVERDUE_LANDING_TICKS};
use lf2_testkit::dist::DistDir;

const LIMIT: u32 = OVERDUE_LANDING_TICKS as u32;
const FIGHTER: u32 = 1;
const PLAYER: usize = 0;
const STANDING: u32 = 0;
const BACK_ROLL: u32 = 101;
const ROLL: u32 = 109;
const FALLING: u32 = 185;
const ON_FIRE: u32 = 203;
const CROUCH: u32 = 215;
const LYING: u32 = 230;
/// Moves of a fighter's own that burn or roll, like those of NTSD's Kiba and Kate's BanditEX.
const FIERY_MOVE: u32 = 298;
const LONG_ROLL: u32 = 295;

/// The frames of Kate's fighters who can turn from burning into the roll.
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
    let mut text = "<bmp_begin>\nname: fighter\n<bmp_end>\n".to_string();
    for (id, state, wait, next, extra) in [
        (STANDING, 0, 3, STANDING, ""),
        (100, 6, 2, BACK_ROLL, ""),
        (BACK_ROLL, 6, 6, 0, ""),
        (108, 6, 3, ROLL, ""),
        (ROLL, 6, 6, 0, ""),
        (ON_FIRE, 18, 1, 204, "hit_j: 100"),
        (204, 18, 1, ON_FIRE, "hit_j: 100"),
        (205, 18, 1, 206, ""),
        (206, 18, 1, 205, ""),
        (CROUCH, 4, 2, 999, ""),
        (219, 4, 2, 999, ""),
        (LYING, 14, 30, 219, ""),
        (231, 14, 30, 219, ""),
        (LONG_ROLL, 6, 200, 999, ""),
        (FIERY_MOVE, 18, 0, 299, ""),
        (299, 18, 0, FIERY_MOVE, ""),
    ] {
        text += &format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {extra} <frame_end>\n"
        );
    }
    for id in 180..=191 {
        text += &format!(
            "<frame> {id} falling pic: 0 state: 12 wait: 3 next: 0 centerx: 40 centery: 79 \
             <frame_end>\n"
        );
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(text.as_bytes()));
    AssetDb::load_from_vfs(Edition::Kate3, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// An arena with one fighter in `frame`. Below the ground `y` is positive.
fn posed(db: &AssetDb, id: u32, frame: u32, y: i32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    place(&mut world, db, PLAYER, id, frame, (500, y));
    world
}

fn place(
    world: &mut WorldState,
    db: &AssetDb,
    slot: usize,
    id: u32,
    frame: u32,
    (x, y): (i32, i32),
) {
    let object = &mut world.pool.slots[slot];
    object.reset();
    object.file_idx = db.file_idx_by_id(id).expect("known id");
    (object.team, object.owner) = (slot as u32 + 1, slot as i32);
    (object.hp, object.max_hp, object.dark_hp) = (500, 500, 500);
    (object.x, object.y, object.z) = (x, y, 420);
    (object.x_position, object.y_position) = (f64::from(x), f64::from(y));
    object.z_position = 420.0;
    (object.x_velocity, object.y_velocity, object.z_velocity) = (0.0, 0.0, 0.0);
    (object.frame_id1, object.frame_id2) = (frame, frame);
    world.pool.exists[slot] = true;
}

fn step(world: &mut WorldState, db: &AssetDb) {
    world.step_frame(db, &FrameInput::default());
}

/// After how many ticks the fighter leaves the frames that wait for a landing, and into which one.
fn way_out(world: &mut WorldState, db: &AssetDb) -> Option<(u32, u32)> {
    (1..=10 * LIMIT).find_map(|tick| {
        step(world, db);
        let frame = world.pool.slots[PLAYER].frame_id1;
        (!matches!(frame, 100 | 101 | 108 | 109 | 203..=206)).then_some((tick, frame))
    })
}

#[test]
fn a_fire_on_the_ground_ends_like_a_fall() {
    let db = synthetic_db();
    let mut world = posed(&db, FIGHTER, ON_FIRE, 0);
    assert_eq!(way_out(&mut world, &db), Some((LIMIT, FALLING)));
    assert!(world.pool.slots[PLAYER].y_velocity < 0.0, "no bounce");
    let mut frames = vec![FALLING];
    for _ in 0..100 {
        step(&mut world, &db);
        let frame = world.pool.slots[PLAYER].frame_id1;
        if frames.last() != Some(&frame) {
            frames.push(frame);
        }
    }
    assert!(frames.contains(&LYING), "{frames:?}");
    assert_eq!(frames.last(), Some(&STANDING), "{frames:?}");
    assert_eq!(world.pool.slots[PLAYER].hp, 500);
}

#[test]
fn a_roll_that_began_in_a_fire_on_the_ground_ends() {
    let db = synthetic_db();
    let mut world = posed(&db, FIGHTER, ON_FIRE, 0);
    for _ in 0..10 {
        step(&mut world, &db);
    }
    world.pool.slots[PLAYER].frame_id1 = 100;
    // The time in the fire counts as well.
    let rest = LIMIT - 10;
    assert_eq!(way_out(&mut world, &db), Some((rest, CROUCH)));
    assert_eq!(world.pool.slots[PLAYER].y, 0);
}

#[test]
fn a_roll_below_the_ground_ends_on_it() {
    let db = synthetic_db();
    for y in [0, 27] {
        let mut world = posed(&db, FIGHTER, 108, y);
        assert_eq!(way_out(&mut world, &db), Some((LIMIT, CROUCH)), "from {y}");
        let object = &world.pool.slots[PLAYER];
        assert_eq!((object.y_position, object.y_velocity), (0.0, 0.0));
    }
}

/// Presses every key in turn and gives the frames that the player goes through, until they stand.
fn frames_until_up(world: &mut WorldState, db: &AssetDb, limit: u32) -> Vec<u32> {
    let mut frames = vec![];
    for tick in 0..limit {
        let mut input = FrameInput::default();
        input.slot_inputs[0] = Some(InputState {
            attack: tick % 20 < 2,
            jump: (5..7).contains(&(tick % 20)),
            defend: (10..12).contains(&(tick % 20)),
            right: tick % 20 >= 15,
            ..Default::default()
        });
        world.step_frame(db, &input);
        let object = &world.pool.slots[PLAYER];
        if frames.last() != Some(&object.frame_id1) {
            frames.push(object.frame_id1);
        }
        if object.frame_id1 < 20 && object.y == 0 {
            break;
        }
    }
    frames
}

#[test]
fn a_fall_that_was_left_below_the_ground_ends_on_it() {
    let db = synthetic_db();
    for frame in 180..=191 {
        let mut world = posed(&db, FIGHTER, frame, 48);
        for _ in 1..LIMIT {
            step(&mut world, &db);
            let object = &world.pool.slots[PLAYER];
            let at = (object.frame_id1, object.y);
            assert!((180..=191).contains(&at.0) && at.1 == 48, "{frame}: {at:?}");
        }
        step(&mut world, &db);
        assert_eq!(world.pool.slots[PLAYER].y, 0, "{frame}");
        let frames = frames_until_up(&mut world, &db, 200);
        assert!(frames.iter().any(|f| matches!(f, 230 | 231)), "{frames:?}");
        assert!(frames.last().is_some_and(|&f| f < 20), "{frames:?}");
        assert_eq!(world.pool.slots[PLAYER].hp, 500);
    }
    // Right on the ground the original has a rule of its own: it throws them up a little.
    for frame in 180..=191 {
        let mut world = posed(&db, FIGHTER, frame, 0);
        let frames = frames_until_up(&mut world, &db, LIMIT + 200);
        assert!(
            frames.last().is_some_and(|&f| f < 20),
            "{frame}: {frames:?}"
        );
    }
}

#[test]
fn those_who_still_fall_land_by_themselves() {
    let db = synthetic_db();
    for frame in [ON_FIRE, 108, 180, 186] {
        let mut world = posed(&db, FIGHTER, frame, -9000);
        let lands = (1..).find(|_| {
            step(&mut world, &db);
            let object = &world.pool.slots[PLAYER];
            assert_eq!(object.overdue_landing.0, 0);
            object.y == 0
        });
        assert!(lands.is_some_and(|tick| tick > LIMIT), "{frame} {lands:?}");
    }
}

#[test]
fn hit_pauses_neither_count_nor_start_it_over() {
    let db = synthetic_db();
    let mut world = posed(&db, FIGHTER, ON_FIRE, 0);
    let mut free = 0;
    let out = (0..10 * LIMIT).find(|tick| {
        // Another weak hit every ten ticks.
        if tick % 10 == 0 {
            world.pool.slots[PLAYER].shaking = -3;
        }
        free += u32::from(world.pool.slots[PLAYER].shaking == 0);
        step(&mut world, &db);
        world.pool.slots[PLAYER].frame_id1 == FALLING
    });
    assert!(out.is_some());
    assert_eq!(free, LIMIT);
}

#[test]
fn moves_with_frames_of_their_own_go_on() {
    let db = synthetic_db();
    for frame in [FIERY_MOVE, LONG_ROLL] {
        let mut world = posed(&db, FIGHTER, frame, 0);
        for _ in 0..3 * LIMIT {
            step(&mut world, &db);
            let object = &world.pool.slots[PLAYER];
            assert!((LONG_ROLL..300).contains(&object.frame_id1));
            assert_eq!(object.overdue_landing.0, 0);
        }
    }
}

#[test]
fn both_ends_of_a_rollback_match_land_in_the_same_tick() {
    let db = synthetic_db();
    let mut world = posed(&db, FIGHTER, ON_FIRE, 0);
    for _ in 0..LIMIT - 3 {
        step(&mut world, &db);
    }
    let mut snapshot = posed(&db, FIGHTER, STANDING, 0);
    snapshot.copy_from(&world);
    let timeline = |world: &mut WorldState| -> Vec<(u32, u64)> {
        let tick = |_| {
            step(world, &db);
            (world.pool.slots[PLAYER].frame_id1, world.state_hash64())
        };
        (0..8).map(tick).collect()
    };
    let first = timeline(&mut world);
    let burning = first.iter().filter(|(frame, _)| *frame != FALLING);
    assert_eq!(burning.count(), 2);
    world.copy_from(&snapshot);
    assert_eq!(timeline(&mut world), first);

    // A machine that has lost count is found out before the landing.
    let mut other = snapshot.clone();
    other.pool.slots[PLAYER].overdue_landing.0 -= 1;
    assert_ne!(other.state_hash64(), snapshot.state_hash64());
}

/// In all editions everybody gets out of all frames that wait for a landing, on the ground and below.
#[test]
#[ignore = "needs the real game data in dist/"]
fn nobody_in_any_edition_waits_for_good() {
    let dist = DistDir::locate();
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        let mut waited = 0;
        for file in db.files.iter().filter(|file| file.obj_type == 0) {
            // Those who lie in the ground can fall in frames with another state, if only in NTSD.
            for frame in 180..=191 {
                let mut world = posed(&db, file.id, frame, 48);
                let frames = frames_until_up(&mut world, &db, 10 * LIMIT);
                let up = frames.last().is_some_and(|&f| f < 20);
                assert!(up, "{edition:?} {} from {frame}: {frames:?}", file.id);
            }
            for frame in [100, 101, 108, 109, 203, 204, 205, 206] {
                let state = file.frames.get(frame).map_or(0, |f| f.state);
                if !matches!(state, 6 | 18) {
                    continue;
                }
                for y in [0, 27] {
                    let mut world = posed(&db, file.id, frame as u32, y);
                    let out = way_out(&mut world, &db);
                    // A few go on from the fire to the roll, or the other way round.
                    let soon = out.is_some_and(|(tick, _)| tick <= LIMIT);
                    assert!(soon, "{edition:?} {} from {frame} at {y}: {out:?}", file.id);
                    waited += u32::from(out.is_some_and(|(tick, _)| tick == LIMIT));
                }
            }
        }
        assert!(waited > 100, "{edition:?}: only {waited} needed the limit");
    }
}

/// Every throw of every edition, struck down in the tick in which it should let go. The victim is below
/// the ground at that moment, and gets up again.
#[test]
#[ignore = "needs the real game data in dist/"]
fn a_throw_that_is_struck_down_does_not_leave_anybody_in_the_ground() {
    const CAUGHT: usize = 130;
    let dist = DistDir::locate();
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        let (mut throws, mut below) = (0, 0);
        for file in db.files.iter().filter(|file| file.obj_type == 0) {
            let throwing = (0..400).filter(|&id| {
                file.frames.get(id).is_some_and(|frame| {
                    let hold = &frame.cpoint;
                    let speed = hold.throwvx;
                    let throws = !matches!(speed, 0 | -842_150_451) && speed.abs() < 1000;
                    frame.state == 9 && hold.kind == 1 && throws
                })
            });
            for id in throwing {
                throws += 1;
                let mut world = posed(&db, 1, CAUGHT as u32, 0);
                assert!(world.spawn_fighter(&db, PLAYER, 1, 1, 500, 420, true));
                place(&mut world, &db, 20, file.id, id as u32, (460, 0));
                world.pool.slots[20].cpoint_catcher = PLAYER as i32;
                // The first blow meets armour or a guard: nobody lets go, but there is a pause.
                world.pool.slots[20].shaking = -5;
                let victim = &mut world.pool.slots[PLAYER];
                (victim.frame_id1, victim.frame_id2) = (CAUGHT as u32, CAUGHT as u32);
                (victim.cpoint_caught, victim.blink_time) = (20, 0);
                step(&mut world, &db);
                // The second one does not.
                world.pool.slots[20].frame_id1 = 220;
                step(&mut world, &db);
                let victim = &world.pool.slots[PLAYER];
                let sunk = victim.y > 0 && (180..=191).contains(&victim.frame_id1);
                below += u32::from(sunk);
                world.pool.exists[20] = false;
                let frames = frames_until_up(&mut world, &db, LIMIT + 200);
                let who = format!("{edition:?} {} at {id}", file.id);
                assert!(frames.last().is_some_and(|&f| f < 20), "{who}: {frames:?}");
                assert!(
                    !sunk || frames.iter().any(|f| matches!(f, 230 | 231)),
                    "{who}"
                );
            }
        }
        println!("{edition:?}: {below} of {throws} throws leave the victim below the ground");
        assert!(below > 20, "{edition:?}: {below} of {throws}");
    }
}

/// The longest time that the player burns or rolls on the ground, with `jump` tapped all the while, and
/// the last frame of it.
fn longest_wait(world: &mut WorldState, db: &AssetDb, jump: bool) -> (u32, u32) {
    let (mut wait, mut longest) = (0, (0, 0));
    for tick in 0..10 * LIMIT {
        let mut input = FrameInput::default();
        input.slot_inputs[0] = Some(InputState {
            jump: jump && tick % 2 == 0,
            ..Default::default()
        });
        world.step_frame(db, &input);
        let object = &world.pool.slots[PLAYER];
        let waits = object.y >= 0 && matches!(object.frame_id1, 100 | 101 | 108 | 109 | 203..=206);
        wait = if waits { wait + 1 } else { 0 };
        longest = longest.max((wait, object.frame_id1));
    }
    longest
}

/// Every other step of Firce777's run sets people alight without throwing them. KateEX stands in that
/// fire, and Firzen can jump into the roll from it.
#[test]
#[ignore = "needs the real game data in dist/"]
fn weak_fire_does_not_burn_for_good() {
    let dist = DistDir::locate();
    for edition in [Edition::Kate1, Edition::Kate2, Edition::Kate3] {
        let db = dist.load_edition_db(edition);
        for (victim, jump, last) in [(51, false, 203..=204), (55, true, 100..=101)] {
            // The runner takes the step that `count` leads to.
            let mut world = (0..20)
                .find_map(|count| {
                    let mut world = posed(&db, victim, STANDING, 0);
                    assert!(world.spawn_fighter(&db, PLAYER, victim, 1, 500, 420, true));
                    world.pool.slots[PLAYER].blink_time = 0;
                    place(&mut world, &db, 20, 54, 9, (580, 0));
                    world.pool.slots[20].facing = 1;
                    world.pool.slots[20].move_counter = count;
                    step(&mut world, &db);
                    let burns = world.pool.slots[PLAYER].frame_id1 == ON_FIRE;
                    burns.then_some(world)
                })
                .expect("one of the steps sets people alight");
            world.pool.exists[20] = false;
            let (longest, frame) = longest_wait(&mut world, &db, jump);
            // The hit pause comes on top of the limit.
            assert!(
                (LIMIT..LIMIT + 5).contains(&longest),
                "{edition:?} {victim}: {longest}"
            );
            assert!(last.contains(&frame), "{edition:?} {victim}: {frame}");
        }
    }
}

/// Woody's second jump leads into the roll, also when he is on the ground or below it by then.
#[test]
#[ignore = "needs the real game data in dist/"]
fn a_jump_of_woody_that_is_cut_short_ends() {
    let dist = DistDir::locate();
    for edition in [Edition::Kate1, Edition::Kate2, Edition::Kate3] {
        let db = dist.load_edition_db(edition);
        for (frame, y) in [(79, 0), (289, 27)] {
            let mut world = posed(&db, 10, frame, y);
            let longest = longest_wait(&mut world, &db, false);
            assert_eq!(longest, (LIMIT, ROLL), "{edition:?} from {frame} at {y}");
            let object = &world.pool.slots[PLAYER];
            assert_eq!((object.y, object.frame_id1 < 20), (0, true));
        }
    }
}
