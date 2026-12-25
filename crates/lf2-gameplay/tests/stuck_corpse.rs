//! A dead enemy must not hang the stage, even when attacks never let its body land or a computer
//! player never lets go of it (`STUCK_CORPSE_TICKS`). The same goes for a character that came on with
//! 0 HP, but only while somebody holds it.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState, STUCK_CORPSE_TICKS};
use lf2_testkit::dist::DistDir;

const FIGHTER: u32 = 1;
/// Catches whoever is in front of it, just by standing there. Firzen does so in Kate's editions.
const GRABBER: u32 = 2;
const CATCHING: u32 = 120;
const CAUGHT: u32 = 130;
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
id: 2   type: 0 file: data\grabber.dat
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
        (CAUGHT, 18, 3, 0),
        (180, 12, 3, 0),
        (181, 12, 3, 0),
        (182, 12, 3, 0),
        (183, 12, 3, 0),
        (212, 4, 1, 0),
        (219, 15, 3, 999),
        (230, 14, 30, 219),
        (368, 3, 3000, 180),
    ] {
        let cpoint = match frame {
            CAUGHT => "cpoint: kind: 2 x: 42 y: 39 cpoint_end:",
            _ => "",
        };
        fighter.push_str(&format!(
            "<frame> {frame} pose pic: 0 state: {state} wait: {wait} next: {next} \
             centerx: 40 centery: 79 {cpoint} \
             bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end: <frame_end>\n"
        ));
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    let grabber = format!(
        "<bmp_begin>\nname: Grabber\n<bmp_end>\n\
         <frame> 0 pose pic: 0 state: 0 wait: 3 next: 999 centerx: 39 centery: 79 \
         itr: kind: 3 x: 40 y: 16 w: 25 h: 65 \
         catchingact: {CATCHING} {CATCHING} caughtact: {CAUGHT} {CAUGHT} itr_end: \
         bdy: kind: 0 x: 21 y: 18 w: 43 h: 62 bdy_end: <frame_end>\n\
         <frame> {CATCHING} catch pic: 0 state: 9 wait: 2 next: {CATCHING} centerx: 36 centery: 79 \
         cpoint: kind: 1 x: 67 y: 39 vaction: {CAUGHT} hurtable: 1 decrease: 3 cpoint_end: \
         bdy: kind: 0 x: 19 y: 15 w: 28 h: 65 bdy_end: <frame_end>\n\
         <frame> {CAUGHT} caught pic: 0 state: 10 wait: 3 next: 0 centerx: 39 centery: 79 \
         cpoint: kind: 2 x: 41 y: 39 cpoint_end: <frame_end>\n"
    );
    vfs.write_file("data/grabber.dat", encrypt_dat(grabber.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A player and a dead enemy, whose fields `setup` completes.
fn stage_with(db: &AssetDb, setup: impl FnOnce(&mut lf2_gameplay::Object)) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, FIGHTER, 1, 400, 420, true));
    let enemy = &mut world.pool.slots[ENEMY];
    enemy.reset();
    enemy.file_idx = db.file_idx_by_id(FIGHTER).expect("known id");
    (enemy.team, enemy.owner, enemy.max_hp) = (5, ENEMY as i32, 500);
    (enemy.x, enemy.z) = (900, 420);
    (enemy.x_position, enemy.z_position) = (900.0, 420.0);
    setup(enemy);
    world.pool.exists[ENEMY] = true;
    world
}

/// Runs `ticks` frames, with the body put into `frame` at height `y` before each of them.
fn keep_up(world: &mut WorldState, db: &AssetDb, ticks: u16, frame: u32, y: i32) {
    for _ in 0..ticks {
        let enemy = &mut world.pool.slots[ENEMY];
        enemy.frame_id1 = frame;
        (enemy.y, enemy.y_position, enemy.y_velocity) = (y, f64::from(y), -3.0);
        world.step_frame(db, &FrameInput::default());
    }
}

fn juggle(world: &mut WorldState, db: &AssetDb, ticks: u16) {
    keep_up(world, db, ticks, FALLING, -60);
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

/// Kate's Katian holds on until a button is pressed, which a computer player without a living
/// opponent never does.
#[test]
fn a_body_nobody_lets_go_of_is_gone_in_the_end() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| enemy.hp = 0);
    keep_up(&mut world, &db, STUCK_CORPSE_TICKS - 1, CAUGHT, 4);
    assert!(world.pool.exists[ENEMY]);
    keep_up(&mut world, &db, 1, CAUGHT, 4);
    assert!(!world.pool.exists[ENEMY], "the stage can go on");
}

/// NTSD's paper bombs leave a character behind that plays an endless frame for the enemies' side.
#[test]
fn a_helper_that_stays_without_hp_is_gone_in_the_end() {
    let db = synthetic_db();
    let mut world = stage_with(&db, |enemy| {
        (enemy.hp, enemy.clone, enemy.frame_id1) = (0, 0, SCENE);
    });
    let mut stays = |ticks: u16| {
        for _ in 0..ticks {
            world.step_frame(&db, &FrameInput::default());
        }
        world.pool.exists[ENEMY]
    };
    assert!(stays(STUCK_CORPSE_TICKS - 1));
    assert!(!stays(1), "the stage can go on");
}

/// The count restarts whenever the body lies, and nobody else is counted. A character that came on
/// with 0 HP is not dead, it times a scene.
#[test]
fn only_a_body_that_never_lies_is_counted() {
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

    for (mode, hp, max_hp) in [
        (GameMode::Vs, 0, 500),
        (GameMode::Stage, 20, 500),
        (GameMode::Stage, 0, 0),
    ] {
        let mut world = stage_with(&db, |enemy| (enemy.hp, enemy.max_hp) = (hp, max_hp));
        world.mode = mode;
        juggle(&mut world, &db, 3);
        assert_eq!(world.corpse_timers.0, [0; 400], "{mode:?} {hp} {max_hp}");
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

/// Two players side by side in front of an enemy that came on with 0 HP, like the actors of a scene.
fn seized(db: &AssetDb, grabber: u32, enemy_id: u32, frame: u32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    for slot in 0..2 {
        assert!(world.spawn_fighter(db, slot, grabber, 1, 600, 420, true));
        let object = &mut world.pool.slots[slot];
        (object.x, object.z, object.facing, object.frame_id1) = (600, 420, 0, 0);
        (object.x_position, object.y_position, object.z_position) = (600.0, 0.0, 420.0);
    }
    let enemy = &mut world.pool.slots[ENEMY];
    enemy.reset();
    enemy.file_idx = db.file_idx_by_id(enemy_id).expect("known id");
    (enemy.team, enemy.owner) = (5, ENEMY as i32);
    (enemy.hp, enemy.dark_hp, enemy.max_hp) = (0, 0, 0);
    enemy.frame_id1 = frame;
    (enemy.x, enemy.z) = (633, 420);
    (enemy.x_position, enemy.z_position) = (633.0, 420.0);
    world.pool.exists[ENEMY] = true;
    world
}

fn is_held(world: &WorldState, db: &AssetDb) -> bool {
    let enemy = &world.pool.slots[ENEMY];
    let file = db.file(enemy.file_idx).expect("known file");
    let frame = file.frames.get(enemy.frame_id1 as usize);
    world.pool.exists[ENEMY] && frame.is_some_and(|frame| frame.cpoint.kind == 2)
}

/// Whoever stands there free takes the enemy from the other, who is then free to take it back.
fn fight_over_it_ends(db: &AssetDb, mut world: WorldState) {
    for tick in 0..STUCK_CORPSE_TICKS {
        world.step_frame(db, &FrameInput::default());
        assert!(is_held(&world, db), "{:?}: free at {tick}", db.edition);
    }
    world.step_frame(db, &FrameInput::default());
    assert!(!world.pool.exists[ENEMY], "the stage can go on");
}

#[test]
fn an_enemy_without_hp_that_two_players_fight_over_is_gone_in_the_end() {
    let db = synthetic_db();
    fight_over_it_ends(&db, seized(&db, GRABBER, FIGHTER, SCENE));
}

/// It happened to two of them at the player's side on 44:2 of the second edition.
///
/// Run via: `cargo test -p lf2-gameplay --release --test stuck_corpse -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn two_firzens_of_kate_do_not_fight_over_an_enemy_for_good() {
    let dist = DistDir::locate();
    for edition in [Edition::Kate1, Edition::Kate2, Edition::Kate3] {
        let mut db = dist.load_edition_db(edition);
        // The enemies of the first stage would get in between.
        db.stages.stages.clear();
        fight_over_it_ends(&db, seized(&db, 55, 53, 0));
    }
}

/// Scenes are timed with them, and some hide in the air until the player is ready.
#[test]
fn whoever_came_on_without_hp_is_counted_only_while_held() {
    let db = synthetic_db();
    for (frame, y) in [(SCENE, 0), (FALLING, -60)] {
        let mut world = stage_with(&db, |enemy| (enemy.hp, enemy.max_hp) = (0, 0));
        keep_up(&mut world, &db, STUCK_CORPSE_TICKS + 10, frame, y);
        assert!(world.pool.exists[ENEMY], "{frame} at {y}");
        assert_eq!(world.corpse_timers.0, [0; 400], "{frame} at {y}");
    }

    let mut world = stage_with(&db, |enemy| (enemy.hp, enemy.max_hp) = (0, 0));
    keep_up(&mut world, &db, STUCK_CORPSE_TICKS - 1, CAUGHT, 4);
    assert_eq!(world.corpse_timers.0[ENEMY], STUCK_CORPSE_TICKS - 1);
    keep_up(&mut world, &db, 1, SCENE, 0);
    assert_eq!(world.corpse_timers.0[ENEMY], 0, "let go");
    keep_up(&mut world, &db, STUCK_CORPSE_TICKS - 1, CAUGHT, 4);
    assert!(world.pool.exists[ENEMY]);
}
