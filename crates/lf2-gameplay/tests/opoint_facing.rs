//! How many objects an `opoint` releases and where they face (spawn loop of `0x0041BC90`). The
//! original reads `facing` as a signed number: above 10 the tens are a count, while a negative value
//! such as the -2 of Jan's chasing ball releases one object that faces right.

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, Object, WorldState};

const FIGHTER: u32 = 1;
const STAR: u32 = 219;

fn db_with_facing(facing: i32) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
id: 219 type: 3 file: data\star.dat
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
                 opoint: kind: 1 x: 40 y: 40 action: 40 dvx: 0 dvy: 0 oid: 219 facing: {facing} \
                 opoint_end: <frame_end>\n"
            )
            .as_bytes(),
        ),
    );
    vfs.write_file(
        "data/star.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Star\n<bmp_end>\n\
              <frame> 40 star pic: 0 state: 3005 wait: 90 next: 1000 centerx: 40 centery: 40 \
              <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// Every star released by a caster that faces `caster`.
fn stars(facing: i32, caster: u8) -> Vec<Object> {
    let db = db_with_facing(facing);
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(&db, 0, FIGHTER, 1, 400, 420, true));
    let fighter = &mut world.pool.slots[0];
    (fighter.frame_id1, fighter.frame_id4) = (59, 59);
    fighter.facing = caster;
    for _ in 0..3 {
        world.step_frame(&db, &FrameInput::default());
    }
    let star = db.file_idx_by_id(STAR).expect("known id");
    (0..MAX_OBJECTS)
        .filter(|&i| world.pool.exists[i] && world.pool.slots[i].file_idx == star)
        .map(|i| world.pool.slots[i])
        .collect()
}

fn released(facing: i32, caster: u8) -> Vec<u8> {
    stars(facing, caster)
        .iter()
        .map(|star| star.facing)
        .collect()
}

#[test]
fn a_negative_facing_releases_one_object_facing_right() {
    for caster in [FACING_RIGHT, FACING_LEFT] {
        assert_eq!(released(-2, caster), [FACING_RIGHT], "caster {caster}");
    }
}

#[test]
fn tens_are_a_count_and_units_a_direction() {
    for (caster, turned) in [(FACING_RIGHT, FACING_LEFT), (FACING_LEFT, FACING_RIGHT)] {
        assert_eq!(released(0, caster), [caster]);
        assert_eq!(released(1, caster), [turned]);
        assert_eq!(released(10, caster), [FACING_RIGHT]);
        assert_eq!(released(30, caster), [caster; 3]);
        assert_eq!(released(21, caster), [turned; 2]);
    }
}

/// Without a speed of its own a fan opens the same way on both sides: the object that goes left also
/// goes up, whichever way the caster faces.
#[test]
fn a_fan_to_the_left_is_no_mirror_image() {
    for caster in [FACING_RIGHT, FACING_LEFT] {
        let speeds: Vec<_> = stars(30, caster)
            .iter()
            .map(|star| (star.x_velocity, star.z_velocity))
            .collect();
        assert_eq!(
            speeds,
            [(-5.0, -5.0), (0.0, 0.0), (5.0, 5.0)],
            "caster {caster}"
        );
    }
}

/// Hunter's arrow rain in Kate's editions asks for 200 at once. Only free slots limit the count, and
/// the objects fan out evenly to both sides.
#[test]
fn a_large_count_is_released_whole() {
    let fan = stars(2000, FACING_RIGHT);
    assert_eq!(fan.len(), 200);
    assert_eq!(fan[0].z_velocity, -5.0);
    assert_eq!(fan[199].z_velocity, 5.0);
    assert_eq!(stars(9990, FACING_RIGHT).len(), MAX_OBJECTS - 50);
}
