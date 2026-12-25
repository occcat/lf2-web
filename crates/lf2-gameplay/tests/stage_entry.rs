//! Where the units of a stage come on and which way they face, by the rules of `0x00437400`.

use lf2_core::{Edition, Lf2Prng, MemoryVfs, FACING_LEFT, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{Object, ObjectPool, StageRuntime, StageSpawnEnv, StageUnitSpawnState};
use std::collections::BTreeSet;

const FIGHTER: i32 = 30;
const HERO: i32 = 1000;
const DRINK: i32 = 122;
const SCREEN: i32 = 794;
const ANYWHERE: i32 = -1000;

/// Two chapters on a background much wider than the first phases' `bound:`.
const STAGES: &str = "
<stage> id: 0
<phase> bound: 1000
  id: 30 hp: 50 times: 2 x: 150
  id: 30 hp: 50 x: 400
<phase_end>
<phase> bound: 1500
  id: 30 hp: 50 x: 400
<phase_end>
<phase> bound: 1000
  id: 30 hp: 0 act: 326 x: 1001
  id: 30 hp: 50 act: 326 x: 1001
  id: 30 hp: 0 x: 1001
<phase_end>
<stage_end>
<stage> id: 1
<phase> bound: 1000 id: 1000 hp: 50 <phase_end>
<stage_end>
<stage> id: 10
<phase> bound: 1000 id: 1000 hp: 50 <phase_end>
<stage_end>
";

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    let fighters: String = [1, 2, 4, 5, 6, 7, 8, 9, 10, 11, FIGHTER]
        .map(|id| format!("id: {id} type: 0 file: data\\fighter.dat\n"))
        .concat();
    let list = format!("<object>\n{fighters}id: 122 type: 6 file: data\\drink.dat\n<object_end>\n");
    vfs.write_file("data/data.txt", list.into_bytes());
    let frames = "<bmp_begin>\nname: X\n<bmp_end>\n\
                  <frame> 0 a pic: 0 state: 0 wait: 3 next: 0 centerx: 40 centery: 79 <frame_end>\n\
                  <frame> 9 b pic: 0 state: 2 wait: 3 next: 9 centerx: 40 centery: 79 <frame_end>\n\
                  <frame> 326 c pic: 0 state: 7 wait: 0 next: 326 centerx: 39 centery: 79 \
                  bdy: kind: 0 x: 21 y: -100 w: 43 h: 62 bdy_end: <frame_end>\n";
    for file in ["data/fighter.dat", "data/drink.dat"] {
        vfs.write_file(file, encrypt_dat(frames.as_bytes()));
    }
    vfs.write_file("data/stage.dat", encrypt_dat(STAGES.as_bytes()));
    AssetDb::load_from_vfs(
        Edition::Vanilla,
        &vfs,
        "data/data.txt",
        Some("data/stage.dat"),
    )
    .expect("synthetic db")
}

/// Brings on 300 units one after the other and returns them with the draws each of them took.
fn enter(id: i32, spawn_x: i32, bound: i32) -> Vec<(Object, u32)> {
    let db = synthetic_db();
    let (mut rng, mut stage) = (Lf2Prng::new(), StageRuntime::new());
    let env = StageSpawnEnv {
        bound,
        ..Default::default()
    };
    (0..300)
        .map(|_| {
            let mut pool = ObjectPool::new();
            let mut unit = StageUnitSpawnState {
                id,
                spawn_x,
                ..Default::default()
            };
            let before = rng.index_j();
            let slot = stage.spawn_unit(&mut pool, &db, &mut rng, &mut unit, 0, env);
            let draws = (rng.index_j() + 3000 - before) % 3000;
            (pool.slots[slot as usize], draws)
        })
        .collect()
}

/// The lowest and highest place of the units.
fn span(units: &[(Object, u32)]) -> (i32, i32) {
    let places = || units.iter().map(|(unit, _)| unit.x);
    (places().min().unwrap(), places().max().unwrap())
}

#[test]
fn a_given_place_is_the_left_end_of_300_pixels() {
    let units = enter(FIGHTER, 400, 1000);
    let (low, high) = span(&units);
    assert!((400..410).contains(&low), "{low}");
    assert!((690..700).contains(&high), "{high}");
    assert!(units.iter().all(|(_, draws)| *draws == 2), "depth, place");
}

#[test]
fn units_without_a_place_come_from_beyond_either_end_of_the_phase() {
    let units = enter(FIGHTER, ANYWHERE, 1000);
    assert!(
        units.iter().all(|(_, draws)| *draws == 3),
        "depth, side, place"
    );
    let (left, right): (Vec<_>, Vec<_>) = units.into_iter().partition(|(unit, _)| unit.x < 0);
    let (low, high) = span(&left);
    assert!((-449..-430).contains(&low), "{low}");
    assert!((-169..=-150).contains(&high), "{high}");
    let (low, high) = span(&right);
    assert!((1150..1170).contains(&low), "{low}");
    assert!((1431..=1449).contains(&high), "{high}");
}

#[test]
fn units_face_left_from_the_last_screen_of_the_phase_on() {
    for bound in [120, 1000, 1500] {
        for (unit, _) in enter(FIGHTER, 400, bound) {
            let expected = if unit.x > bound - SCREEN {
                FACING_LEFT
            } else {
                FACING_RIGHT
            };
            assert_eq!(unit.facing, expected, "{} of {bound}", unit.x);
        }
    }
}

#[test]
fn newcomers_start_as_the_constructor_leaves_them() {
    let (fighter, _) = enter(FIGHTER, 400, 1000).remove(0);
    let speeds = (fighter.x_velocity, fighter.y_velocity, fighter.z_velocity);
    assert_eq!(speeds, (0.1, 0.0, 0.1), "only the fall is cleared");
    assert_eq!((fighter.frame_id1, fighter.frame_id2), (9, 0));
    let (drink, _) = enter(DRINK, 400, 1000).remove(0);
    let speeds = (drink.x_velocity, drink.y_velocity, drink.z_velocity);
    assert_eq!((drink.y, speeds), (-300, (0.1, 0.1, 0.1)));
    assert_eq!((drink.frame_id1, drink.frame_id2), (0, 0));
}

#[test]
fn every_phase_brings_its_own_bound() {
    let db = synthetic_db();
    let (mut pool, mut rng) = (ObjectPool::new(), Lf2Prng::new());
    let mut stage = StageRuntime::new();
    stage.set_bg_bounds(3000, 350, 470);
    stage.start_stage(0, &mut pool, &db, &mut rng);
    let facing = |pool: &ObjectPool, stage: &StageRuntime, entry: usize| {
        let slot = stage.active_queue[entry].slots().next().unwrap();
        pool.slots[slot].facing
    };
    assert_eq!(facing(&pool, &stage, 1), FACING_LEFT);

    // The second unit of an entry goes by the same phase.
    let first = stage.active_queue[0].slots().next().unwrap();
    pool.exists[first] = false;
    stage.tick_active_spawns(&mut pool, &db, &mut rng);
    assert_eq!(stage.active_queue[0].unit_state.spawned_count, 2);
    let second = &pool.slots[stage.active_queue[0].slots().next().unwrap()];
    assert_eq!(second.facing == FACING_LEFT, second.x > 1000 - SCREEN);

    stage.enter_next_phase(&mut pool, &db, &mut rng);
    assert_eq!(facing(&pool, &stage, 0), FACING_RIGHT);
}

/// Whoever hides with 0 HP until somebody knocks them down has to be within reach.
#[test]
fn nobody_hides_beyond_the_bound() {
    let db = synthetic_db();
    let (mut pool, mut rng) = (ObjectPool::new(), Lf2Prng::new());
    let mut stage = StageRuntime::new();
    stage.set_bg_bounds(3000, 350, 470);
    stage.start_stage(0, &mut pool, &db, &mut rng);
    stage.enter_next_phase(&mut pool, &db, &mut rng);
    stage.enter_next_phase(&mut pool, &db, &mut rng);
    let place = |entry: usize| {
        let slot = stage.active_queue[entry].slots().next().unwrap();
        pool.slots[slot].x
    };
    assert_eq!(place(0), 1000);
    assert!(place(1) > 1000, "walks in");
    assert!(place(2) > 1000, "only times a scene");
}

#[test]
fn the_heroes_are_shuffled_again_when_a_chapter_starts() {
    let db = synthetic_db();
    let (mut pool, mut rng) = (ObjectPool::new(), Lf2Prng::new());
    let mut stage = StageRuntime::new();
    let mut draws = |stage: &mut StageRuntime, id: u32| {
        let before = rng.index_j();
        stage.start_stage(id, &mut pool, &db, &mut rng);
        rng.index_j() - before
    };
    assert_eq!(draws(&mut stage, 10), 100 + 2, "50 swaps, depth, place");
    assert_eq!(draws(&mut stage, 1), 2, "the same chapter goes on");
    assert_eq!(stage.hero_bag_cursor, 2);
    assert_eq!(draws(&mut stage, 10), 100 + 2);
    assert_eq!(stage.hero_bag_cursor, 1);

    let heroes: BTreeSet<u32> = enter(HERO, 400, 1000)
        .iter()
        .map(|(hero, _)| db.file(hero.file_idx).unwrap().id)
        .collect();
    assert_eq!(heroes, BTreeSet::from([1, 2, 4, 5, 6, 7, 8, 9, 10, 11]));
}
