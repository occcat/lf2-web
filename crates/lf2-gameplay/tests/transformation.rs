//! Frame states that turn an object into another one. States 4000 to 4999 come from NTSD's own
//! program: its data has the new object go on with the frame of the same number. States 8000 to 8999
//! are the original's and start the new object over in other colours, see `docs/original-parity.md`.

use lf2_core::{Edition, GameMode, MemoryVfs, MAX_FRAMES, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, WorldState};
use lf2_testkit::dist::DistDir;

const PUPPET: u32 = 1;
const MASTER: u32 = 2;
/// Turns into the master, who has a frame of the same number.
const UNMASK: u32 = 120;
/// The same, but the master has no such frame.
const VANISH: u32 = 130;
/// The original's kind of transformation. The master has that frame too.
const RESHAPE: u32 = 140;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\puppet.dat\nid: 2 type: 0 file: data\\master.dat\n\
          <object_end>\n<background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let frame = |id: u32, state: u32, wait: u32, next: u32| {
        format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 <frame_end>\n"
        )
    };
    let puppet = [
        frame(0, 0, 3, 0),
        frame(UNMASK, 4000 + MASTER, 1, 999),
        frame(VANISH, 4000 + MASTER, 1, 999),
        frame(RESHAPE, 8000 + MASTER, 1, 999),
    ];
    let master = [
        frame(0, 0, 90, 0),
        frame(UNMASK, 15, 2, UNMASK + 1),
        frame(UNMASK + 1, 15, 90, 999),
        frame(RESHAPE, 15, 90, 999),
    ];
    for (file, name, frames) in [
        ("data/puppet.dat", "Puppet", puppet.concat()),
        ("data/master.dat", "Master", master.concat()),
    ] {
        let dat = format!("<bmp_begin>\nname: {name}\n<bmp_end>\n{frames}");
        vfs.write_file(file, encrypt_dat(dat.as_bytes()));
    }
    AssetDb::load_from_vfs(Edition::Ntsd, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// Object and frame that a puppet is on after each of the first ticks.
fn play(frame: u32) -> [(u32, u32); 5] {
    let db = synthetic_db();
    let mut world = WorldState::new(Edition::Ntsd);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(&db, 0, PUPPET, 1, 600, 400, true));
    let object = &mut world.pool.slots[0];
    (object.frame_id1, object.frame_id2) = (frame, frame);
    [(); 5].map(|()| {
        world.step_frame(&db, &FrameInput::default());
        let object = &world.pool.slots[0];
        (db.file(object.file_idx).unwrap().id, object.frame_id1)
    })
}

#[test]
fn a_transformed_object_goes_on_with_the_same_frame() {
    let (kept, then) = ((MASTER, UNMASK), (MASTER, UNMASK + 1));
    assert_eq!(play(UNMASK), [kept, kept, then, then, then]);
}

#[test]
fn it_stands_if_the_other_object_lacks_that_frame() {
    assert_eq!(play(VANISH), [(MASTER, 0); 5]);
}

#[test]
fn the_transformation_of_the_original_starts_over() {
    assert_eq!(play(RESHAPE), [(MASTER, 0); 5]);
}

const COPYCAT: u32 = 5;
/// Whom he copies. The victim has a move that turns it into [`FRIEND`].
const VICTIM: u32 = 52;
const FRIEND: u32 = 7;
const WALKING: [u32; 4] = [5, 6, 7, 8];
const GUARD: u32 = 110;
/// Where everybody who turns back starts.
const TURNING_BACK: u32 = 245;
/// Turns the copycat into whomever he copied last.
const COPY: u32 = 298;
/// Turns the victim into its friend.
const CALL: u32 = 143;
/// What the original adds to the picture numbers after that, for other colours.
const COLOURS: i32 = 140;
const DOUBLE: usize = 20;

/// Every frame has a picture of its own, with the number of the frame.
fn db_with_a_copycat() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 5 type: 0 file: data\\copycat.dat\nid: 52 type: 0 file: data\\victim.dat\n\
          id: 7 type: 0 file: data\\friend.dat\n\
          <object_end>\n<background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let frame = |id: u32, state: u32, wait: u32, next: u32| {
        format!(
            "<frame> {id} f pic: {id} state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 <frame_end>\n"
        )
    };
    let mut common = frame(0, 0, 3, 0) + &frame(GUARD, 7, 12, 999);
    for id in WALKING {
        common += &frame(id, 1, 3, 999);
    }
    for (file, name, own) in [
        (
            "data/copycat.dat",
            "Copycat",
            frame(TURNING_BACK, 9, 1, 999) + &frame(COPY, 501, 1, 999),
        ),
        (
            "data/victim.dat",
            "Victim",
            frame(CALL, 8000 + FRIEND, 1, 999),
        ),
        ("data/friend.dat", "Friend", String::new()),
    ] {
        let dat = format!(
            "<bmp_begin>\nname: {name}\nwalking_frame_rate 3\nwalking_speed 4.0\n\
             walking_speedz 2.0\n<bmp_end>\n{common}{own}"
        );
        vfs.write_file(file, encrypt_dat(dat.as_bytes()));
    }
    AssetDb::load_from_vfs(Edition::Kate2, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn step(world: &mut WorldState, db: &AssetDb, keys: InputState) {
    let mut input = FrameInput::default();
    input.slot_inputs[0] = Some(keys);
    world.step_frame(db, &input);
}

/// Who is in `slot`, and what its picture number is above that of its frame.
fn look(world: &WorldState, db: &AssetDb, slot: usize) -> (u32, i32) {
    let object = &world.pool.slots[slot];
    let file = db.file(object.file_idx).unwrap();
    let frame = file.frames.get(object.frame_id1 as usize).unwrap();
    assert_eq!(frame.pic, object.frame_id1);
    (file.id, object.pic_no_gain)
}

/// A copycat with a double, both of whom became the victim and then its friend.
fn world_with_a_copycat_as_the_friend(db: &AssetDb) -> WorldState {
    let mut world = WorldState::new(Edition::Kate2);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, COPYCAT, 1, 600, 400, true));
    let mut double = world.pool.slots[0];
    double.clone = 0;
    world.pool.slots[DOUBLE] = double;
    world.pool.exists[DOUBLE] = true;
    let copycat = &mut world.pool.slots[0];
    copycat.transformed_to_id = VICTIM as i32;
    (copycat.frame_id1, copycat.frame_id2) = (COPY, COPY);
    step(&mut world, db, InputState::default());
    for slot in [0, DOUBLE] {
        assert_eq!(look(&world, db, slot), (VICTIM, 0));
        let victim = &mut world.pool.slots[slot];
        (victim.frame_id1, victim.frame_id2) = (CALL, CALL);
    }
    step(&mut world, db, InputState::default());
    world
}

#[test]
fn whoever_turns_into_another_by_the_rule_of_the_original_changes_colours() {
    let db = db_with_a_copycat();
    let mut world = world_with_a_copycat_as_the_friend(&db);
    for _ in 0..30 {
        for slot in [0, DOUBLE] {
            assert_eq!(look(&world, &db, slot), (FRIEND, COLOURS));
        }
        step(&mut world, &db, InputState::default());
    }
}

/// The original keeps the offset, which has him stand and walk in the poses of an attack on the run.
#[test]
fn a_copycat_who_turns_back_has_his_own_pictures_again() {
    let db = db_with_a_copycat();
    let mut world = world_with_a_copycat_as_the_friend(&db);
    let keys = [
        InputState {
            defend: true,
            ..InputState::default()
        },
        InputState {
            jump: true,
            ..InputState::default()
        },
        InputState {
            attack: true,
            ..InputState::default()
        },
    ];
    for keys in keys {
        assert_eq!(look(&world, &db, 0), (FRIEND, COLOURS));
        step(&mut world, &db, keys);
    }
    assert_eq!(world.pool.slots[0].frame_id1, TURNING_BACK);
    let mut seen = Vec::new();
    for tick in 0..40 {
        for slot in [0, DOUBLE] {
            assert_eq!(look(&world, &db, slot), (COPYCAT, 0), "tick {tick}");
        }
        seen.push(world.pool.slots[0].frame_id1);
        let keys = InputState {
            right: tick >= 15,
            ..InputState::default()
        };
        step(&mut world, &db, keys);
    }
    for frame in [TURNING_BACK, 0].into_iter().chain(WALKING) {
        assert!(seen.contains(&frame), "{frame} in {seen:?}");
    }
}

/// The rule is NTSD's alone, and it holds because its data comes in pairs of the same number.
///
/// Run via: `cargo test -p lf2-gameplay --release --test transformation -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn only_ntsd_transforms_this_way_and_nearly_always_in_pairs() {
    let dist = DistDir::locate();
    for edition in Edition::ALL {
        let db = dist.load_edition_db(edition);
        let (mut paired, mut alone) = (0, Vec::new());
        for file in &db.files {
            for at in 0..MAX_FRAMES {
                let state = file.frames.get(at).map_or(0, |frame| frame.state);
                if !(4000..5000).contains(&state) {
                    continue;
                }
                let (_, target) = db.file_by_id(state - 4000).expect("known object");
                if target.frames.is_present(at as i32) {
                    paired += 1;
                } else {
                    alone.push((file.id, at));
                }
            }
        }
        let expected = match edition {
            Edition::Ntsd => (27, vec![(11, 128), (11, 345)]),
            _ => (0, Vec::new()),
        };
        assert_eq!((paired, alone), expected, "{}", edition.as_str());
    }
}

/// Kakuzu's defend+up+jump ends in object 57, whose half of the move releases the four hearts.
#[test]
#[ignore = "needs the real game data in dist/"]
fn kakuzu_releases_all_four_hearts() {
    const KAKUZU: u32 = 25;
    const WITHOUT_HEARTS: u32 = 57;
    const HEARTS: [u32; 4] = [450, 451, 452, 453];
    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    let mut world = WorldState::new(Edition::Ntsd);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(&db, 0, KAKUZU, 1, 400, 400, true));
    let mut released = [false; HEARTS.len()];
    for tick in 0..60 {
        let keys = InputState {
            defend: tick == 0,
            up: tick == 1,
            jump: tick == 2,
            ..InputState::default()
        };
        let mut input = FrameInput::default();
        input.slot_inputs[0] = Some(keys);
        world.step_frame(&db, &input);
        for slot in (0..MAX_OBJECTS).filter(|&slot| world.pool.exists[slot]) {
            let id = db.file(world.pool.slots[slot].file_idx).unwrap().id;
            if let Some(heart) = HEARTS.iter().position(|&heart| heart == id) {
                released[heart] = true;
            }
        }
    }
    let kakuzu = db.file(world.pool.slots[0].file_idx).unwrap().id;
    assert_eq!((kakuzu, released), (WITHOUT_HEARTS, [true; HEARTS.len()]));
}
