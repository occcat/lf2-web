//! A catcher whose pair is gone returns to frame 0, whatever its type (`0x00418C30`). Projectile
//! grabs are written around that rule: their frame 0 is where the grab winds down.

use lf2_core::{Edition, GameMode, MemoryVfs, ObjSlot, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{cpoint_chain_single, FrameInput, WorldState};
use lf2_testkit::dist::DistDir;

const FIGHTER: u32 = 1;
/// Shaped like NTSD's Tsukuyomi crow 220: the grab frame loops until the pair breaks.
const CROW: u32 = 220;
/// Shaped like Kate's bat 225: a grab outside state 9 that keeps spawning.
const BAT: u32 = 225;
/// Shaped like Kate's arrow 260: the catch point of a frame outside state 9 names an injury.
const ARROW: u32 = 260;
const STANDING: u32 = 0;
const FALLING: u32 = 180;
const CAUGHT: u32 = 130;
const HOLD: u32 = 274;

fn synthetic_db() -> AssetDb {
    synthetic_db_of(Edition::Vanilla)
}

fn synthetic_db_of(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
id: 220 type: 3 file: data\crow.dat
id: 225 type: 3 file: data\bat.dat
id: 260 type: 3 file: data\arrow.dat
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
            b"<bmp_begin>\nname: Fighter\n<bmp_end>\n\
              <frame> 0 standing pic: 0 state: 0 wait: 3 next: 999 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 130 caught pic: 1 state: 10 wait: 3 next: 0 centerx: 40 centery: 79 \
              cpoint: kind: 2 x: 40 y: 40 cpoint_end: <frame_end>\n\
              <frame> 180 falling pic: 2 state: 12 wait: 3 next: 0 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 230 lying pic: 3 state: 14 wait: 30 next: 219 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 212 jumping pic: 5 state: 4 wait: 1 next: 0 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 219 crouch pic: 4 state: 6 wait: 3 next: 999 centerx: 40 centery: 79 <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/crow.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Crow\n<bmp_end>\n\
              <frame> 0 terminate pic: 0 state: 3005 wait: 0 next: 1000 centerx: 40 centery: 82 <frame_end>\n\
              <frame> 274 torturing pic: 1 state: 9 wait: 60 next: 274 centerx: 40 centery: 82 \
              cpoint: kind: 1 x: 42 y: 30 injury: 5 vaction: 130 cover: 11 hurtable: 1 decrease: 3 \
              cpoint_end: <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/bat.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Bat\n<bmp_end>\n\
              <frame> 0 fly pic: 0 state: 3000 wait: 3 next: 0 centerx: 40 centery: 40 <frame_end>\n\
              <frame> 274 grab pic: 1 state: 3000 wait: 2 next: 274 centerx: 40 centery: 40 \
              cpoint: kind: 1 x: 7 y: 41 vaction: 130 hurtable: 1 cpoint_end: \
              opoint: kind: 1 x: 47 y: 43 action: 0 dvx: 0 dvy: 0 oid: 225 facing: 0 opoint_end: \
              <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/arrow.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Arrow\n<bmp_end>\n\
              <frame> 0 fly pic: 0 state: 3000 wait: 3 next: 0 centerx: 24 centery: 40 <frame_end>\n\
              <frame> 274 grab pic: 1 state: 3005 wait: 2 next: 274 centerx: 24 centery: 40 \
              cpoint: kind: 1 x: 60 y: 10 injury: 40 vaction: 130 hurtable: 0 cpoint_end: \
              <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A fighter in slot 0 held by projectile `id`, whose slot is returned.
fn held_by(db: &AssetDb, id: u32) -> (WorldState, usize) {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 400, 420, true));
    let slot = world.pool.find_free_slot(50).expect("free slot").as_usize();
    let catcher = &mut world.pool.slots[slot];
    catcher.reset();
    catcher.file_idx = db.file_idx_by_id(id).expect("known id");
    (catcher.team, catcher.facing) = (2, FACING_RIGHT);
    (catcher.x, catcher.z) = (400, 420);
    (catcher.x_position, catcher.z_position) = (400.0, 420.0);
    catcher.frame_id1 = HOLD;
    (catcher.cpoint_catcher, catcher.cpoint_hold_timer) = (0, 300);
    world.pool.exists[slot] = true;
    let victim = &mut world.pool.slots[0];
    (victim.frame_id1, victim.cpoint_caught) = (CAUGHT, slot as i32);
    (world, slot)
}

fn steps(world: &mut WorldState, db: &AssetDb, count: usize) {
    for _ in 0..count {
        world.step_frame(db, &FrameInput::default());
    }
}

#[test]
fn a_projectile_keeps_hold_while_the_pair_lasts() {
    let db = synthetic_db();
    let (mut world, crow) = held_by(&db, CROW);
    steps(&mut world, &db, 200);
    assert_eq!(world.pool.slots[crow].frame_id1, HOLD);
    assert_eq!(world.pool.slots[0].frame_id1, CAUGHT);
    assert!(world.pool.slots[0].hp < 500);
}

/// `0x004187B0` puts the victim in the hands of the catcher, and hurts it, on frames in state 9 only.
#[test]
fn a_projectile_outside_the_catching_state_neither_moves_nor_hurts_its_victim() {
    for edition in Edition::ALL {
        let db = synthetic_db_of(edition);
        let (mut world, arrow) = held_by(&db, ARROW);
        steps(&mut world, &db, 30);
        let victim = &world.pool.slots[0];
        assert_eq!((victim.x, victim.y, victim.z), (400, 0, 420), "{edition:?}");
        assert_eq!(victim.hp, 500, "{edition:?}");
        // They stay a pair all the same.
        assert_eq!(victim.frame_id1, CAUGHT, "{edition:?}");
        assert_eq!(world.pool.slots[arrow].frame_id1, HOLD, "{edition:?}");

        let (mut world, _) = held_by(&db, CROW);
        steps(&mut world, &db, 1);
        assert_ne!(world.pool.slots[0].z, 420, "{edition:?}");
        assert_eq!(world.pool.slots[0].hp, 495, "{edition:?}");
    }
}

#[test]
fn a_projectile_ends_its_grab_once_the_victim_is_gone() {
    let db = synthetic_db();
    // Knocked out of the hold by someone else, back on its feet, or removed altogether.
    for frame in [Some(FALLING), Some(STANDING), None] {
        let (mut world, crow) = held_by(&db, CROW);
        steps(&mut world, &db, 10);
        assert_eq!(world.pool.slots[crow].frame_id1, HOLD);
        match frame {
            Some(frame) => world.pool.slots[0].frame_id1 = frame,
            None => world.pool.exists[0] = false,
        }
        steps(&mut world, &db, 4);
        assert!(!world.pool.exists[crow], "victim on {frame:?}: still held");
    }
}

/// `0x00418C30` lifts whoever is let go to -2 in the exact height only. The whole one, which is drawn
/// and hit, follows with the next movement. A hit pause puts that off.
#[test]
fn whoever_is_let_go_keeps_the_whole_height_until_the_next_movement() {
    const LET_GO: u32 = 212;
    let db = synthetic_db();
    for pause in [0, -3] {
        let (mut world, crow) = held_by(&db, CROW);
        steps(&mut world, &db, 10);
        world.pool.exists[crow] = false;
        let victim = &mut world.pool.slots[0];
        (victim.y, victim.y_position, victim.shaking) = (28, 28.0, pause);
        cpoint_chain_single(&mut world.pool, &db, ObjSlot(0));
        let victim = &world.pool.slots[0];
        assert_eq!((victim.frame_id1, victim.y_velocity), (LET_GO, -3.0));
        assert_eq!((victim.y_position, victim.y), (-2.0, 28), "pause {pause}");

        let still = (0..10).take_while(|_| {
            steps(&mut world, &db, 1);
            world.pool.slots[0].y == 28
        });
        assert_eq!(still.count(), pause.unsigned_abs() as usize);
        assert!(world.pool.slots[0].y < 0, "pause {pause}");
    }
}

#[test]
fn a_grab_without_a_victim_stops_spawning() {
    let db = synthetic_db();
    let (mut world, bat) = held_by(&db, BAT);
    world.pool.slots[0].frame_id1 = STANDING;
    steps(&mut world, &db, 300);
    assert_eq!(world.pool.slots[bat].frame_id1, 0);
    let bats = (50..MAX_OBJECTS).filter(|&i| world.pool.exists[i]).count();
    assert!(bats <= 2, "{bats} bats alive");
}

/// What happens to a victim over a scene.
#[derive(Debug, PartialEq)]
struct Grab {
    /// Tick it is caught on, and the first tick it is free again.
    caught: usize,
    released: Option<usize>,
    /// Where it hangs from the start.
    at: (f64, f64),
    /// The most hp it is ever short of, out of 500.
    damage: i32,
}

/// Plays `ticks` of object `id` starting on `frame` at height `y`, facing `victim` at `distance`.
fn play_grab(
    db: &AssetDb,
    (id, frame, y): (u32, u32, i32),
    (victim, distance): (u32, i32),
    ticks: usize,
) -> Option<Grab> {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    let mut arena = db.backgrounds[0].clone();
    (arena.width, arena.zboundary_min, arena.zboundary_max) = (2400, 300, 500);
    world.set_background(&arena, 0);
    assert!(world.spawn_fighter(db, 0, id, 1, 1200, 400, true));
    assert!(world.spawn_fighter(db, 1, victim, 2, 1200 + distance, 400, true));
    let catcher = &mut world.pool.slots[0];
    (catcher.y, catcher.y_position) = (y, f64::from(y));
    (catcher.frame_id1, catcher.facing) = (frame, FACING_RIGHT);
    world.pool.slots[1].facing = FACING_LEFT;

    let (mut grab, mut lowest): (Option<Grab>, i32) = (None, 500);
    for tick in 1..=ticks {
        world.step_frame(db, &FrameInput::default());
        let victim = &world.pool.slots[1];
        let held = matches!(victim.frame_id1, 130 | 132);
        lowest = lowest.min(victim.hp);
        match &mut grab {
            None if held => {
                grab = Some(Grab {
                    caught: tick,
                    released: None,
                    at: (victim.x_position, victim.y_position),
                    damage: 0,
                });
            }
            Some(grab) if !held => _ = grab.released.get_or_insert(tick),
            _ => {}
        }
    }
    grab.map(|grab| Grab {
        damage: 500 - lowest,
        ..grab
    })
}

/// The expected values come from the original's battle loop, which plays these scenes the same way
/// in all three editions. Holding the victim outside state 9 would move it and cost it more hp: 260 from frame 90 did 95 damage that way.
///
/// Run via: `cargo test -p lf2-gameplay --release --test grab_release -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn kates_projectiles_treat_their_victims_as_in_the_original() {
    let dist = DistDir::locate();
    let scenes = [
        (260, 90, Some(2), (1197.5, 25.0), 70),
        (260, 109, None, (1218.0, -9.0), 0),
        (260, 300, None, (1191.5, 25.0), 0),
        (230, 41, Some(26), (1204.5, 26.0), 15),
        (230, 96, Some(24), (1195.5, 26.0), 79),
        (230, 98, Some(24), (1216.0, 26.0), 79),
    ];
    for edition in [Edition::Kate1, Edition::Kate2, Edition::Kate3] {
        let db = dist.load_edition_db(edition);
        for (id, frame, released, at, damage) in scenes {
            let (y, distance) = if id == 260 { (-30, 8) } else { (-13, 2) };
            let grab = play_grab(&db, (id, frame, y), (0, distance), 60);
            let expected = Grab {
                caught: 1,
                released,
                at,
                damage,
            };
            assert_eq!(grab, Some(expected), "{edition:?}: {id} from frame {frame}");
        }
    }
}

/// Karasu (230) lets go on a frame outside state 9, so it takes the original's rule to keep the
/// timing. The move is no weaker for it: 145 damage either way.
#[test]
#[ignore = "needs the real game data in dist/"]
fn kankuros_karasu_grabs_as_long_and_hurts_as_much_as_in_the_original() {
    const KANKURO: u32 = 14;
    /// Where defend, down, jump starts.
    const SUMMON: u32 = 240;
    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    for victim in [1, 3, 6] {
        for (distance, caught, x) in [(120, 10, 1311.0), (240, 13, 1431.0)] {
            let grab = play_grab(&db, (KANKURO, SUMMON, 0), (victim, distance), 330);
            let expected = Grab {
                caught,
                released: Some(caught + 70),
                at: (x, 1.0),
                damage: 145,
            };
            assert_eq!(grab, Some(expected), "victim {victim} at {distance}");
        }
    }
}
