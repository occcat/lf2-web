//! F9 leaves no enemy standing: whoever has no HP left falls in the end (`SWEPT_TICKS`).

use lf2_core::{Edition, FileIdx, GameMode, MemoryVfs, VirtualKey};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, Object, WorldState, SWEPT_TICKS};
use lf2_testkit::dist::DistDir;

const ENEMY: usize = 20;
const BOTTLE: usize = 30;
const PLAYER_BOTTLE: usize = 31;
/// The two frames of a move that leads back to itself. With a body, and with the body far above.
const BREATH: [u32; 2] = [300, 301];
const FAR_ABOVE: u32 = 302;
/// A move that ends by itself after 40 ticks.
const SHORT: u32 = 303;
/// A long scene that begins with a fall.
const SCENE: u32 = 304;
const DRINKING: [u32; 2] = [55, 56];
const LYING: u32 = 230;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\nid: 123 type: 6 file: data\\beer.dat\n\
          <object_end>\n<background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let near = "bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:";
    let above = "bdy: kind: 0 x: 0 y: -20000 w: 1 h: 1 bdy_end:";
    let hand = |act| format!("{near} wpoint: kind: 1 x: 50 y: 24 weaponact: {act} wpoint_end:");
    let mut fighter = String::from("<bmp_begin>\nname: Fighter\n<bmp_end>\n");
    let falling = (180..=191).map(|frame| (frame, 12, 3, 0, "", near.to_owned()));
    let moves = [
        (0, 0, 3, 0, "", near.to_owned()),
        (219, 15, 3, 999, "", near.to_owned()),
        (LYING, 14, 60, 219, "", near.to_owned()),
        (LYING + 1, 14, 60, 219, "", near.to_owned()),
        (BREATH[0], 3, 3, BREATH[1], "", near.to_owned()),
        (BREATH[1], 3, 3, BREATH[0], "", near.to_owned()),
        (FAR_ABOVE, 3, 3, FAR_ABOVE, "", above.to_owned()),
        (SHORT, 3, 39, 999, "", near.to_owned()),
        (SCENE, 3, 599, 999, "", near.to_owned()),
        (DRINKING[0], 17, 3, DRINKING[1], "hit_d: 999", hand(31)),
        (DRINKING[1], 17, 3, DRINKING[0], "hit_d: 999", hand(31)),
    ];
    for (frame, state, wait, next, keys, body) in falling.chain(moves) {
        fighter.push_str(&format!(
            "<frame> {frame} pose pic: 0 state: {state} wait: {wait} next: {next} {keys} \
             centerx: 40 centery: 79 {body} <frame_end>\n"
        ));
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    let mut beer = String::from("<bmp_begin>\nname: Beer\nweapon_hp: 200\n<bmp_end>\n");
    for frame in [0, 31] {
        beer.push_str(&format!(
            "<frame> {frame} beer pic: 0 state: 1001 wait: 3 next: {frame} centerx: 24 centery: 47 \
             wpoint: kind: 2 x: 24 y: 24 wpoint_end: <frame_end>\n"
        ));
    }
    vfs.write_file("data/beer.dat", encrypt_dat(beer.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A player, and an enemy who has just got into `frame`.
fn stage_with(db: &AssetDb, frame: u32) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, 1, 1, 400, 420, true));
    put_enemy(&mut world, db.file_idx_by_id(1).expect("known id"), frame);
    world
}

fn put_enemy(world: &mut WorldState, file: FileIdx, frame: u32) {
    // Nobody else comes on.
    world.stage_runtime.phase_spawned = true;
    let enemy = &mut world.pool.slots[ENEMY];
    enemy.reset();
    enemy.file_idx = file;
    (enemy.team, enemy.owner, enemy.frame_id1) = (5, ENEMY as i32, frame);
    (enemy.hp, enemy.dark_hp, enemy.max_hp, enemy.mp) = (500, 500, 500, 500);
    (enemy.x, enemy.x_position) = (1200, 1200.0);
    (enemy.z, enemy.z_position) = (420, 420.0);
    world.pool.exists[ENEMY] = true;
}

/// Puts a bottle of beer into the hands of whoever is in `slot`, and lets them drink. Milk could give
/// back some HP before it breaks.
fn drink(world: &mut WorldState, db: &AssetDb, slot: usize, bottle: usize) {
    let beer = &mut world.pool.slots[bottle];
    beer.reset();
    beer.file_idx = db.file_idx_by_id(123).expect("beer");
    (beer.hp, beer.weapon_hp) = (500, 200);
    (beer.weapon_type, beer.holder_id) = (-1, slot as i32);
    world.pool.exists[bottle] = true;
    let drinker = &mut world.pool.slots[slot];
    (drinker.weapon_type, drinker.weapon_id) = (6, bottle as i32);
    drinker.frame_id1 = DRINKING[0];
}

fn run(world: &mut WorldState, db: &AssetDb, ticks: u16) {
    for _ in 0..ticks {
        world.step_frame(db, &FrameInput::default());
    }
}

/// Function keys are read in every other tick.
fn press_f9(world: &mut WorldState, db: &AssetDb) {
    world.cheat_herofighter = true;
    let input = FrameInput {
        fkeys: vec![VirtualKey::F9 as u8],
        ..Default::default()
    };
    let uses = world.f9_uses;
    while world.f9_uses == uses {
        world.step_frame(db, &input);
    }
}

fn enemy(world: &WorldState) -> &Object {
    &world.pool.slots[ENEMY]
}

fn enemy_mut(world: &mut WorldState) -> &mut Object {
    &mut world.pool.slots[ENEMY]
}

fn is_falling(world: &WorldState) -> bool {
    (180..=191).contains(&enemy(world).frame_id1)
}

#[test]
fn an_enemy_whose_move_never_ends_falls_at_the_limit() {
    let db = synthetic_db();
    let mut world = stage_with(&db, BREATH[0]);
    press_f9(&mut world, &db);
    assert_eq!((enemy(&world).hp, enemy(&world).swept.0), (0, 1));
    run(&mut world, &db, SWEPT_TICKS - 1);
    assert!(BREATH.contains(&enemy(&world).frame_id1));
    run(&mut world, &db, 1);
    assert!(is_falling(&world), "in {}", enemy(&world).frame_id1);
    run(&mut world, &db, 100);
    assert!(!world.pool.exists[ENEMY], "vanishes like everybody else");
}

#[test]
fn whoever_falls_before_the_limit_does_so_when_the_move_ends() {
    let db = synthetic_db();
    let mut world = stage_with(&db, SHORT);
    press_f9(&mut world, &db);
    let mut ticks = 0;
    while !is_falling(&world) {
        run(&mut world, &db, 1);
        ticks += 1;
        assert!(ticks < 50, "in {}", enemy(&world).frame_id1);
    }
}

#[test]
fn nobody_is_counted_without_f9() {
    let db = synthetic_db();
    let mut world = stage_with(&db, BREATH[0]);
    run(&mut world, &db, SWEPT_TICKS + 100);
    assert_eq!((enemy(&world).hp, enemy(&world).swept.0), (500, 0));
    // Some of Kate's enemies come on without HP. F9 takes nothing from them.
    enemy_mut(&mut world).hp = 0;
    run(&mut world, &db, SWEPT_TICKS + 100);
    press_f9(&mut world, &db);
    run(&mut world, &db, SWEPT_TICKS + 100);
    assert_eq!(enemy(&world).swept.0, 0);
    assert!(BREATH.contains(&enemy(&world).frame_id1));
}

#[test]
fn the_count_stands_still_or_starts_over() {
    let db = synthetic_db();
    let mut world = stage_with(&db, BREATH[0]);
    press_f9(&mut world, &db);
    run(&mut world, &db, 100);
    assert_eq!(enemy(&world).swept.0, 101);

    // Neither a hit pause nor a body far away counts. The latter has a limit of its own.
    let mut paused = world.clone();
    enemy_mut(&mut paused).shaking = 20;
    run(&mut paused, &db, 10);
    assert_eq!(enemy(&paused).swept.0, 101);
    let mut far = world.clone();
    enemy_mut(&mut far).frame_id1 = FAR_ABOVE;
    run(&mut far, &db, 10);
    assert_eq!(enemy(&far).swept.0, 101);

    // Whoever plays a scene after a fall has the whole time for it.
    let mut scene = world.clone();
    enemy_mut(&mut scene).frame_id1 = LYING;
    run(&mut scene, &db, 1);
    assert_eq!(enemy(&scene).swept.0, 1);

    // Whoever has HP again or fights for the players has nothing to do with it any more.
    let mut healed = world.clone();
    enemy_mut(&mut healed).hp = 100;
    run(&mut healed, &db, 1);
    assert_eq!(enemy(&healed).swept.0, 0);
    let mut joined = world.clone();
    enemy_mut(&mut joined).team = 1;
    run(&mut joined, &db, 1);
    assert_eq!(enemy(&joined).swept.0, 0);
}

#[test]
fn an_enemy_who_drinks_lets_go_when_f9_breaks_the_bottle() {
    let db = synthetic_db();
    let mut world = stage_with(&db, 0);
    drink(&mut world, &db, ENEMY, BOTTLE);
    drink(&mut world, &db, 0, PLAYER_BOTTLE);
    run(&mut world, &db, 20);
    let drinks =
        |world: &WorldState, slot: usize| DRINKING.contains(&world.pool.slots[slot].frame_id1);
    assert!(drinks(&world, ENEMY) && drinks(&world, 0));
    assert!(world.pool.slots[BOTTLE].hp < 500);
    press_f9(&mut world, &db);
    // One tick each to break the bottle, to notice it, and to fall.
    run(&mut world, &db, 3);
    assert!(!world.pool.exists[BOTTLE] && !world.pool.exists[PLAYER_BOTTLE]);
    assert!(is_falling(&world), "in {}", enemy(&world).frame_id1);

    // The player goes on as in the original, and a key ends it.
    run(&mut world, &db, 100);
    assert!(!world.pool.exists[ENEMY]);
    assert!(drinks(&world, 0));
    let mut defend = FrameInput::default();
    defend.slot_inputs[0] = Some(InputState {
        defend: true,
        ..Default::default()
    });
    for _ in 0..4 {
        world.step_frame(&db, &defend);
    }
    assert!(!drinks(&world, 0), "in {}", world.pool.slots[0].frame_id1);
}

#[test]
fn a_bottle_that_is_not_broken_is_drunk_up() {
    let db = synthetic_db();
    let mut world = stage_with(&db, 0);
    drink(&mut world, &db, ENEMY, BOTTLE);
    enemy_mut(&mut world).swept.0 = 1;
    enemy_mut(&mut world).hp = 0;
    run(&mut world, &db, 100);
    assert!(DRINKING.contains(&enemy(&world).frame_id1));
}

#[test]
fn a_snapshot_keeps_the_count() {
    let db = synthetic_db();
    let mut world = stage_with(&db, BREATH[0]);
    press_f9(&mut world, &db);
    run(&mut world, &db, SWEPT_TICKS - 100);
    // Left over from another match.
    let mut snapshot = stage_with(&db, 0);
    snapshot.copy_from(&world);
    let timeline = |world: &mut WorldState| -> Vec<(u32, u64)> {
        let tick = |_| {
            run(world, &db, 1);
            (enemy(world).frame_id1, world.state_hash64())
        };
        (0..200).map(tick).collect()
    };
    let first = timeline(&mut world);
    assert!(!world.pool.exists[ENEMY]);
    world.copy_from(&snapshot);
    assert_eq!(timeline(&mut world), first);

    // A machine that has lost count is found out before the enemy falls.
    let mut other = snapshot.clone();
    enemy_mut(&mut other).swept.0 -= 1;
    assert_ne!(other.state_hash64(), snapshot.state_hash64());
}

/// Presses F9 on an enemy in `frame`, and returns how long it stays. An enemy whom a move of its own
/// heals after that is no longer without HP, and has to be fought.
fn stays(edition: Edition, db: &AssetDb, file: FileIdx, frame: u32, longest: u16) -> Option<u16> {
    let mut world = WorldState::new(edition);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[1], 1);
    assert!(world.spawn_fighter(db, 0, 1, 1, 400, 420, true));
    put_enemy(&mut world, file, frame);
    let falls = |state| state == 12;
    if (db
        .file(file)
        .and_then(|file| file.frames.get(frame as usize)))
    .is_some_and(|frame| falls(frame.state))
    {
        // Nobody falls on the ground.
        (enemy_mut(&mut world).y, enemy_mut(&mut world).y_position) = (-60, -60.0);
    }
    press_f9(&mut world, db);
    (0..longest).find(|_| {
        let player = &mut world.pool.slots[0];
        (player.hp, player.dark_hp) = (500, 500);
        run(&mut world, db, 1);
        !world.pool.exists[ENEMY] || enemy(&world).hp > 0
    })
}

/// Run via: `cargo test -p lf2-gameplay --release --test after_f9 -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn nobody_stays_after_f9_in_any_frame() {
    // The limit, and the longest scene of a boss after the fall.
    const LONGEST: u16 = SWEPT_TICKS + 750;
    for edition in Edition::ALL {
        let db = DistDir::locate().load_edition_db(edition);
        for (index, file) in (0..).zip(&db.files).filter(|(_, file)| file.obj_type == 0) {
            for frame in (0..400).filter(|&frame| file.frames.is_present(frame)) {
                let stay = stays(edition, &db, FileIdx(index), frame as u32, LONGEST);
                assert!(stay.is_some(), "{edition:?} {} in {frame}", file.id);
            }
        }
    }
}

/// The moves that held up stages in play.
#[test]
#[ignore = "needs the real game data in dist/"]
fn the_moves_that_never_ended_do_now() {
    let kate2 = DistDir::locate().load_edition_db(Edition::Kate2);
    let vanilla = DistDir::locate().load_edition_db(Edition::Vanilla);
    let stay = |edition, db: &AssetDb, id, frame| {
        let file = db.file_idx_by_id(id).expect("known id");
        stays(edition, db, file, frame, 2000).expect("goes")
    };
    // Ninetales, Dragonair, and the two bandits who hide in the air.
    for (id, frame) in [(99, 235), (99, 292), (30, 326), (53, 327)] {
        let ticks = stay(Edition::Kate2, &kate2, id, frame);
        assert!(
            (SWEPT_TICKS..SWEPT_TICKS + 120).contains(&ticks),
            "{id} in {frame}: {ticks}"
        );
    }
    // Whoever drinks lies down at once.
    for frame in 55..=58 {
        assert!(stay(Edition::Vanilla, &vanilla, 30, frame) < 100);
        assert!(stay(Edition::Kate2, &kate2, 30, frame) < 100);
    }
}
