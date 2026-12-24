//! Dead enemies must not hang the stage, even when attacks never let them lie down
//! (`STUCK_CORPSE_TICKS`).

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState, STUCK_CORPSE_TICKS};

const FALLING: u32 = 180;
const LYING: u32 = 230;
const SCENE: u32 = 368;
const ENEMY: usize = 20;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 1   type: 0 file: data\fighter.dat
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
        (180, 12, 3, 0),
        (181, 12, 3, 0),
        (182, 12, 3, 0),
        (183, 12, 3, 0),
        (212, 4, 1, 0),
        (219, 15, 3, 999),
        (230, 14, 30, 219),
        (368, 3, 3000, 180),
    ] {
        fighter.push_str(&format!(
            "<frame> {frame} pose pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end: <frame_end>\n"
        ));
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A player and a dead enemy, whose fields `setup` completes.
fn stage_with(db: &AssetDb, setup: impl FnOnce(&mut lf2_gameplay::Object)) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, 1, 1, 400, 420, true));
    let enemy = &mut world.pool.slots[ENEMY];
    enemy.reset();
    enemy.file_idx = db.file_idx_by_id(1).expect("known id");
    (enemy.team, enemy.owner, enemy.max_hp) = (5, ENEMY as i32, 500);
    (enemy.x, enemy.z) = (900, 420);
    (enemy.x_position, enemy.z_position) = (900.0, 420.0);
    setup(enemy);
    world.pool.exists[ENEMY] = true;
    world
}

/// Runs `ticks` frames, with the body thrown back into the air before each of them.
fn juggle(world: &mut WorldState, db: &AssetDb, ticks: u16) {
    for _ in 0..ticks {
        let enemy = &mut world.pool.slots[ENEMY];
        enemy.frame_id1 = FALLING;
        (enemy.y, enemy.y_position, enemy.y_velocity) = (-60, -60.0, -3.0);
        world.step_frame(db, &FrameInput::default());
    }
}

#[test]
fn a_body_kept_in_the_air_changes_sides_in_the_end() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| {
        (enemy.hp, enemy.join_hp, enemy.join_reserve) = (0, 80, 2);
    });
    juggle(&mut world, &db, STUCK_CORPSE_TICKS - 1);
    assert_eq!(world.pool.slots[ENEMY].team, 5);
    juggle(&mut world, &db, 1);
    let ally = &world.pool.slots[ENEMY];
    assert_eq!((ally.team, ally.hp, ally.reserve), (1, 80, 2));
    assert_eq!((ally.y, ally.frame_id1), (0, 219));
}

#[test]
fn a_body_kept_in_the_air_uses_its_next_life_in_the_end() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| (enemy.hp, enemy.reserve) = (0, 2));
    juggle(&mut world, &db, STUCK_CORPSE_TICKS - 1);
    assert_eq!(world.pool.slots[ENEMY].hp, 0);
    juggle(&mut world, &db, 1);
    let enemy = &world.pool.slots[ENEMY];
    assert_eq!((enemy.team, enemy.hp, enemy.reserve), (5, 500, 1));
}

/// The count restarts whenever the body lies, and nobody else is counted.
#[test]
fn only_a_waiting_body_that_never_lies_is_counted() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| (enemy.hp, enemy.join_hp) = (0, 80));
    juggle(&mut world, &db, STUCK_CORPSE_TICKS - 1);
    let enemy = &mut world.pool.slots[ENEMY];
    enemy.frame_id1 = LYING;
    (enemy.y, enemy.y_position, enemy.y_velocity) = (0, 0.0, 0.0);
    world.step_frame(&db, &FrameInput::default());
    assert_eq!(world.corpse_timers.0, [0; 400]);
    juggle(&mut world, &db, STUCK_CORPSE_TICKS - 1);
    assert_eq!(world.pool.slots[ENEMY].team, 5);

    for (mode, hp, join_hp) in [(GameMode::Vs, 0, 80), (GameMode::Stage, 20, 80)] {
        let mut world = stage_with(&db, |enemy| (enemy.hp, enemy.join_hp) = (hp, join_hp));
        world.mode = mode;
        juggle(&mut world, &db, 3);
        assert_eq!(world.corpse_timers.0, [0; 400], "{mode:?} {hp} {join_hp}");
    }
}

/// Bodies with nothing left to do would otherwise fill all slots, and the next enemies could not come.
#[test]
fn a_body_kept_in_the_air_without_another_life_leaves_in_the_end() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| enemy.hp = 0);
    // A living enemy far away keeps the stage from ending.
    let other = ENEMY + 1;
    world.pool.slots[other] = world.pool.slots[ENEMY];
    let guard = &mut world.pool.slots[other];
    (guard.hp, guard.owner, guard.x, guard.x_position) = (500, other as i32, 2300, 2300.0);
    world.pool.exists[other] = true;
    juggle(&mut world, &db, STUCK_CORPSE_TICKS - 1);
    assert!(world.pool.exists[ENEMY]);
    juggle(&mut world, &db, 1);
    assert!(!world.pool.exists[ENEMY]);
}

/// Firzen's ice balls can keep a body frozen where it stands. Whoever is hit pauses with a negative
/// `shaking`.
#[test]
fn a_body_hit_on_the_ground_for_good_changes_sides_in_the_end() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| {
        (enemy.hp, enemy.join_hp, enemy.frame_id1) = (0, 80, SCENE);
    });
    let mut hit_until_it_joins = |limit: u16| {
        (0..limit).find(|_| {
            let enemy = &mut world.pool.slots[ENEMY];
            if enemy.shaking == 0 {
                enemy.shaking = -3;
            }
            world.step_frame(&db, &FrameInput::default());
            world.pool.slots[ENEMY].team == 1
        })
    };
    assert_eq!(hit_until_it_joins(STUCK_CORPSE_TICKS - 1), None);
    assert!(hit_until_it_joins(STUCK_CORPSE_TICKS).is_some());
}

/// A boss may play a long scene on the ground before it falls for the last time.
#[test]
fn a_scene_on_the_ground_is_not_cut_short() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| {
        (enemy.hp, enemy.join_hp, enemy.frame_id1) = (0, 80, SCENE);
    });
    for _ in 0..=STUCK_CORPSE_TICKS {
        world.step_frame(&db, &FrameInput::default());
    }
    let enemy = &world.pool.slots[ENEMY];
    assert_eq!((enemy.team, enemy.frame_id1), (5, SCENE));
    assert_eq!(world.corpse_timers.0, [0; 400]);
}
