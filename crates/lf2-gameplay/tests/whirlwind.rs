//! Hits of Freeze's whirlwind (`0x0042E100`, itr kinds 15 and 16) and the hit filter of the solid
//! freeze effect (`0x00417400`).

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, WorldState};

const FIGHTER: u32 = 1;
const WIND: u32 = 212;
const PULL: u32 = 153;
const PULL_AND_FREEZE: u32 = 160;
const ICE_BLAST: u32 = 170;
const DEFENDING: u32 = 110;
const JUMPING: u32 = 212;
const ICED: u32 = 200;
const BURNING: u32 = 203;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
id: 212 type: 3 file: data\wind.dat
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
    let mut fighter = String::from("<bmp_begin>\nname: Fighter\n<bmp_end>\n");
    for (frame, state, wait, next) in [
        (0, 0, 3, 999),
        (100, 6, 6, 101),
        (101, 6, 6, 0),
        (108, 6, 6, 109),
        (109, 6, 6, 0),
        (110, 7, 60, 999),
        (182, 12, 3, 0),
        (200, 15, 2, 201),
        (201, 13, 90, 202),
        (202, 15, 1, 182),
        (203, 18, 30, 204),
        (204, 18, 30, 203),
        (212, 4, 1, 0),
        (219, 6, 3, 999),
    ] {
        fighter.push_str(&format!(
            "<frame> {frame} pose pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end: <frame_end>\n"
        ));
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    let pull = "itr: kind: 15 x: 0 y: 0 w: 160 h: 170 fall: 70 vrest: 200 injury: 75 \
                zwidth: 30 itr_end:";
    let freeze = "itr: kind: 16 x: 0 y: 0 w: 160 h: 170 fall: 70 vrest: 45 injury: 75 \
                  zwidth: 30 itr_end:";
    let blast = "itr: kind: 0 x: 0 y: 0 w: 160 h: 170 fall: 70 vrest: 45 injury: 20 \
                 effect: 30 itr_end:";
    let wind = |frame: u32, itrs: &str| {
        format!(
            "<frame> {frame} wind pic: 0 state: 15 wait: 9 next: {frame} centerx: 82 \
             centery: 144 {itrs} <frame_end>\n"
        )
    };
    vfs.write_file(
        "data/wind.dat",
        encrypt_dat(
            format!(
                "<bmp_begin>\nname: Wind\n<bmp_end>\n{}{}{}",
                wind(PULL, pull),
                wind(PULL_AND_FREEZE, &format!("{freeze} {pull}")),
                wind(ICE_BLAST, blast)
            )
            .as_bytes(),
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// An enemy wind on `wind` around the fighter in slot 0, who is on `pose`.
fn caught_in(db: &AssetDb, wind: u32, pose: u32) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 400, 420, true));
    world.pool.slots[0].blink_time = 0;
    world.pool.slots[0].frame_id1 = pose;
    let slot = world.pool.find_free_slot(50).expect("free slot").as_usize();
    let object = &mut world.pool.slots[slot];
    object.reset();
    object.file_idx = db.file_idx_by_id(WIND).expect("known id");
    (object.team, object.facing) = (2, FACING_RIGHT);
    (object.x, object.z) = (400, 420);
    (object.x_position, object.z_position) = (400.0, 420.0);
    (object.frame_id1, object.frame_id4) = (wind, wind);
    world.pool.exists[slot] = true;
    world
}

fn step(world: &mut WorldState, db: &AssetDb) {
    world.step_frame(db, &FrameInput::default());
}

#[test]
fn a_whirlwind_lifts_without_knocking_down() {
    let db = synthetic_db();
    for (pose, lifted) in [(0, JUMPING), (DEFENDING, DEFENDING)] {
        let mut world = caught_in(&db, PULL, pose);
        for tick in 0..12 {
            step(&mut world, &db);
            let victim = &world.pool.slots[0];
            assert_eq!(victim.frame_id1, lifted, "pose {pose}, tick {tick}");
        }
        assert!(world.pool.slots[0].y < -20, "pose {pose}: not lifted");
        assert_eq!(world.pool.slots[0].hp, 500);
    }
}

#[test]
fn a_whirlwind_does_not_thaw_its_own_victims() {
    let db = synthetic_db();
    let mut world = caught_in(&db, PULL_AND_FREEZE, 0);
    for _ in 0..3 {
        step(&mut world, &db);
    }
    for tick in 0..30 {
        step(&mut world, &db);
        let frame = world.pool.slots[0].frame_id1;
        assert!((ICED..=ICED + 1).contains(&frame), "tick {tick}: {frame}");
    }
}

/// A lift leaves no vertical impulse behind when it lands during hit stop. Turning the victim to
/// falling frame 182 let it recover in mid-air there and stay in the roll for good.
#[test]
fn a_lift_during_hit_stop_cannot_strand_a_recovery_roll() {
    let db = synthetic_db();
    let mut world = caught_in(&db, PULL, DEFENDING);
    (world.pool.slots[0].shaking, world.pool.slots[0].attacks) = (-5, 2);
    let mut jump = FrameInput::default();
    for tick in 0..240 {
        if tick == 1 {
            world.pool.exists[50] = false; // One hit is enough.
        }
        jump.slot_inputs[0] = Some(InputState {
            jump: tick == 1,
            ..InputState::default()
        });
        world.step_frame(&db, &jump);
    }
    let frame = world.pool.slots[0].frame_id1;
    assert!(
        !matches!(frame, 100 | 101 | 108 | 109),
        "stranded on frame {frame}"
    );
}

#[test]
fn solid_ice_spares_the_frozen_but_not_the_burning() {
    let db = synthetic_db();
    for (pose, hit) in [
        (ICED, false),
        (ICED + 1, false),
        (ICED + 2, false),
        (BURNING, true),
    ] {
        let mut world = caught_in(&db, ICE_BLAST, pose);
        step(&mut world, &db);
        assert_eq!(world.pool.slots[0].hp < 500, hit, "frame {pose}");
    }
}
