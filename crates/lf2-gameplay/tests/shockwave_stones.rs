//! Kate's shockwaves (Mark's and Monk's earthquakes, `bandit_shadow.dat` 172 and 173) leave a
//! stone on an undefined frame every few ticks. In the original engine that stone lands at once,
//! the wave smashes it, and each smashed stone holds the wave up for three ticks. That is what
//! keeps these moves from sweeping the whole stage.

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_LEFT, FACING_RIGHT, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};
use lf2_testkit::dist::DistDir;

const STONE: u32 = 150;
const WAVE: u32 = 313;
/// Wave frames of the synthetic data: one drops stones like Kate's 172, the other does not.
const DROPS_STONES: u32 = 172;
const PLAIN: u32 = 174;
/// Where the opoints of all three moves put the wave: one pixel below the ground, so the stone it
/// drops there lands on its first tick.
const WAVE_Y: i32 = 1;
const START_X: i32 = 600;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
id: 150 type: 2 file: data\stone.dat
id: 313 type: 3 file: data\wave.dat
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
              <frame> 0 stand pic: 0 state: 0 wait: 3 next: 0 centerx: 40 centery: 79 \
              bdy: kind: 0 x: 20 y: 10 w: 40 h: 65 bdy_end: <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/stone.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Stone\nweapon_hp: 800\nweapon_drop_hurt: 200\n<bmp_end>\n\
              <frame> 0 air pic: 0 state: 2000 wait: 3 next: 0 centerx: 29 centery: 40 <frame_end>\n\
              <frame> 20 ground pic: 1 state: 2004 wait: 0 next: 20 centerx: 29 centery: 56 \
              bdy: kind: 0 x: 11 y: 15 w: 36 h: 40 bdy_end: <frame_end>\n",
        ),
    );
    let wave = |frame: u32, extra: &str| {
        format!(
            "<frame> {frame} wave pic: 999 state: 3006 wait: 3 next: {frame} dvx: 20 \
             centerx: 0 centery: 0 hit_a: 10 hit_d: 171 {extra} \
             itr: kind: 0 x: -10 y: -10 w: 20 h: 20 dvx: 6 dvy: -10 fall: 70 vrest: 8 \
             bdefend: 100 injury: 90 zwidth: 20 itr_end: <frame_end>\n"
        )
    };
    let opoint = format!(
        "opoint: kind: 1 x: 0 y: 0 action: 100 dvx: 0 dvy: 0 oid: {STONE} facing: 0 opoint_end:"
    );
    vfs.write_file(
        "data/wave.dat",
        encrypt_dat(
            format!(
                "<bmp_begin>\nname: Wave\n<bmp_end>\n\
                 <frame> 171 end pic: 999 state: 3005 wait: 1 next: 1000 centerx: 0 centery: 0 <frame_end>\n\
                 {}{}",
                wave(DROPS_STONES, &opoint),
                wave(PLAIN, "")
            )
            .as_bytes(),
        ),
    );
    AssetDb::load_from_vfs(Edition::Kate1, &vfs, "data/data.txt", None).expect("synthetic db")
}

fn objects(world: &WorldState, db: &AssetDb, id: u32) -> Vec<usize> {
    let file_idx = db.file_idx_by_id(id);
    (0..MAX_OBJECTS)
        .filter(|&i| world.pool.exists[i] && Some(world.pool.slots[i].file_idx) == file_idx)
        .collect()
}

/// A world with one bystander far away from the lone wave that is about to start.
fn world_with_wave(db: &AssetDb, frame: u32) -> (WorldState, usize) {
    let mut world = WorldState::new(Edition::Kate1);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, 1, 1, 100, 420, true));
    let slot = world.pool.find_free_slot(50).expect("free slot").as_usize();
    let wave = &mut world.pool.slots[slot];
    wave.reset();
    wave.file_idx = db.file_idx_by_id(WAVE).expect("known id");
    (wave.facing, wave.team, wave.hp) = (FACING_RIGHT, 1, 500);
    (wave.x, wave.y, wave.z) = (START_X, WAVE_Y, 420);
    (wave.x_position, wave.y_position, wave.z_position) =
        (f64::from(START_X), f64::from(WAVE_Y), 420.0);
    (wave.frame_id1, wave.frame_id2) = (frame, frame);
    (wave.frame_id3, wave.frame_id4) = (frame, frame);
    world.pool.exists[slot] = true;
    (world, slot)
}

/// Distance the wave covers until its hp runs out, and how many stones it dropped on the way.
fn run_out(db: &AssetDb, frame: u32) -> (i32, usize) {
    let (mut world, wave) = world_with_wave(db, frame);
    let (mut reach, mut stones) = (0, 0);
    for _ in 0..80 {
        world.step_frame(db, &FrameInput::default());
        if world.pool.exists[wave] {
            reach = reach.max(world.pool.slots[wave].x - START_X);
        }
        stones += objects(&world, db, STONE)
            .into_iter()
            .filter(|&slot| world.pool.slots[slot].frame_id1 == 100)
            .count();
    }
    assert!(
        !world.pool.exists[wave]
            || world.pool.slots[wave].file_idx != db.file_idx_by_id(WAVE).unwrap(),
        "the wave never ran out"
    );
    (reach, stones)
}

#[test]
fn a_wave_is_held_up_by_every_stone_it_smashes() {
    let db = synthetic_db();
    let (mut world, wave) = world_with_wave(&db, DROPS_STONES);
    let mut dropped = Vec::new();
    for tick in 1..=24 {
        let (x, held) = {
            let before = &world.pool.slots[wave];
            (before.x, before.shaking != 0)
        };
        let in_the_way = !objects(&world, &db, STONE).is_empty();
        world.step_frame(&db, &FrameInput::default());

        let now = &world.pool.slots[wave];
        assert_eq!((now.y, now.frame_id1), (WAVE_Y, DROPS_STONES));
        assert_eq!(now.x - x, if held { 0 } else { 20 }, "tick {tick}");
        // Within one tick the stone lands, is smashed and stops the wave.
        assert_eq!(now.shaking == 3, in_the_way, "tick {tick}");
        for slot in objects(&world, &db, STONE) {
            let stone = &world.pool.slots[slot];
            assert_eq!((stone.frame_id1, stone.team), (100, 1), "tick {tick}");
            assert_eq!((stone.x, stone.y), (now.x, WAVE_Y), "tick {tick}");
            dropped.push(tick);
        }
    }
    assert!(dropped.len() >= 5, "{dropped:?}");
    assert!(dropped.windows(2).all(|w| w[1] - w[0] == 4), "{dropped:?}");
}

#[test]
fn smashed_stones_cost_a_wave_most_of_its_range() {
    let db = synthetic_db();
    let (free, none) = run_out(&db, PLAIN);
    let (held_up, stones) = run_out(&db, DROPS_STONES);
    assert_eq!(none, 0);
    assert_eq!(stones, 12);
    assert!(free > 900, "a wave without stones only got {free} far");
    assert!((200..=320).contains(&held_up), "{held_up}");
}

struct Quake {
    name: &'static str,
    fighter: u32,
    /// Frame right before the one that throws the wave.
    windup: u32,
    /// How far the wave gets.
    reach: i32,
    /// Per distance the tick of the first hit and the lowest hp of the victim, out of 500.
    hits: [Option<(u32, i32)>; 5],
}

const DISTANCES: [i32; 5] = [115, 175, 250, 325, 400];

/// The original's battle loop reaches 300, 90 and 435 on the same scenes. Two rules that apply to
/// every object make up the whole difference: here an object born from an opoint sits out its
/// first tick, and the tick on which a frame is entered from outside does not count towards its
/// `wait`. The wave therefore drops its first stone two ticks early. With both rules turned off
/// all scenes match the original tick by tick.
const QUAKES: [Quake; 3] = [
    Quake {
        name: "Mark, first quake",
        fighter: 32,
        windup: 256,
        reach: 263,
        hits: [
            Some((13, 410)),
            Some((25, 410)),
            Some((41, 410)),
            None,
            None,
        ],
    },
    Quake {
        name: "Mark, second quake",
        fighter: 32,
        windup: 261,
        reach: 43,
        hits: [None; 5],
    },
    Quake {
        name: "Monk, great quake",
        fighter: 35,
        windup: 264,
        reach: 375,
        hits: [
            Some((8, 450)),
            Some((23, 410)),
            Some((35, 410)),
            Some((43, 410)),
            Some((55, 410)),
        ],
    },
];

/// Hits, damage and range of one quake against a bystander at `distance`.
fn throw_quake(db: &AssetDb, quake: &Quake, distance: i32) -> (Option<(u32, i32)>, i32) {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    let mut arena = db.backgrounds[0].clone();
    (arena.width, arena.zboundary_min, arena.zboundary_max) = (2400, 300, 500);
    world.set_background(&arena, 0);
    assert!(world.spawn_fighter(db, 0, quake.fighter, 1, START_X, 400, true));
    assert!(world.spawn_fighter(db, 1, 1, 2, START_X + distance, 400, true));
    world.pool.slots[1].facing = FACING_LEFT;
    world.pool.slots[0].frame_id1 = quake.windup;
    world.pool.slots[0].wait_counter = 0;

    let (mut first_hit, mut lowest, mut farthest) = (None, 500, 0);
    for tick in 1..=80 {
        world.step_frame(db, &FrameInput::default());
        lowest = lowest.min(world.pool.slots[1].hp);
        if lowest < 500 {
            first_hit.get_or_insert(tick);
        }
        for slot in objects(&world, db, WAVE) {
            let wave = &world.pool.slots[slot];
            if matches!(wave.frame_id1, 172 | 173) {
                farthest = farthest.max(wave.x - START_X);
            }
        }
    }
    (first_hit.map(|tick| (tick, lowest)), farthest)
}

/// Run via: `cargo test -p lf2-gameplay --release --test shockwave_stones -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn kates_quakes_keep_their_hits_damage_and_range() {
    let dist = DistDir::locate();
    for edition in [Edition::Kate1, Edition::Kate2, Edition::Kate3] {
        let db = dist.load_edition_db(edition);
        for quake in &QUAKES {
            let runs = DISTANCES.map(|distance| throw_quake(&db, quake, distance));
            let scene = format!("{} {}", edition.as_str(), quake.name);
            assert_eq!(runs.map(|(hit, _)| hit), quake.hits, "{scene}");
            assert_eq!(runs.map(|(_, reach)| reach), [quake.reach; 5], "{scene}");
        }
    }
}
