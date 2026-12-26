//! An enemy that nobody can hit must not hang the stage (`UNTOUCHABLE_TICKS`).

use lf2_core::{Edition, FileIdx, GameMode, MemoryVfs, VirtualKey};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, Object, WorldState, UNTOUCHABLE_TICKS};
use lf2_testkit::dist::DistDir;

const ENEMY: usize = 20;
const OTHER: usize = 21;
/// Frames that go on for good. The body is where the enemy is, far above or beside it, somewhere
/// around the picture, or missing.
const STAND: u32 = 0;
const FAR_ABOVE: u32 = 300;
const FAR_ASIDE: u32 = 301;
const HIDDEN: u32 = 328;
const NOBODY: u32 = 329;
/// Has two bodies, and one of them is where the enemy is.
const TWO: u32 = 302;
/// Lies, and its body is far above.
const LYING: u32 = 230;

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
    let mut fighter = String::from("<bmp_begin>\nname: Fighter\n<bmp_end>\n");
    let near = "bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:";
    let above = "bdy: kind: 0 x: 0 y: -20000 w: 1 h: 1 bdy_end:";
    for (frame, state, body) in [
        (STAND, 0, near.to_owned()),
        (219, 15, near.to_owned()),
        (FAR_ABOVE, 3, above.to_owned()),
        (LYING, 14, above.to_owned()),
        (
            FAR_ASIDE,
            3,
            "bdy: kind: 0 x: 5000 y: 18 w: 43 h: 62 bdy_end:".to_owned(),
        ),
        (TWO, 3, format!("{above} {near}")),
        (
            HIDDEN,
            3,
            "bdy: kind: 0 x: -210 y: -150 w: 43 h: 62 bdy_end:".to_owned(),
        ),
        (NOBODY, 3, String::new()),
    ] {
        fighter.push_str(&format!(
            "<frame> {frame} pose pic: 0 state: {state} wait: 3 next: {frame} \
             centerx: 40 centery: 79 {body} <frame_end>\n"
        ));
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A player, and an enemy in `frame` who never leaves it.
fn stage_with(db: &AssetDb, frame: u32) -> WorldState {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Stage;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, 1, 1, 400, 420, true));
    put_enemy(&mut world, db, ENEMY, frame);
    world
}

fn put_enemy(world: &mut WorldState, db: &AssetDb, slot: usize, frame: u32) {
    let enemy = &mut world.pool.slots[slot];
    enemy.reset();
    enemy.file_idx = db.file_idx_by_id(1).expect("known id");
    (enemy.team, enemy.owner, enemy.frame_id1) = (5, slot as i32, frame);
    (enemy.hp, enemy.dark_hp, enemy.max_hp) = (10_000, 10_000, 10_000);
    (enemy.x, enemy.x_position) = (1200, 1200.0);
    (enemy.z, enemy.z_position) = (420, 420.0);
    world.pool.exists[slot] = true;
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

fn count(world: &WorldState) -> u16 {
    world.pool.slots[ENEMY].untouchable.0
}

#[test]
fn the_last_enemy_is_defeated_when_nobody_can_hit_it() {
    let db = synthetic_db();
    for frame in [FAR_ABOVE, FAR_ASIDE] {
        let mut world = stage_with(&db, frame);
        run(&mut world, &db, UNTOUCHABLE_TICKS - 1);
        assert_eq!(world.pool.slots[ENEMY].hp, 10_000, "{frame}");
        run(&mut world, &db, 1);
        assert!(!world.pool.exists[ENEMY], "{frame}: the stage can go on");
    }

    // Several of them hold up the stage together, and go together.
    let mut world = stage_with(&db, FAR_ABOVE);
    put_enemy(&mut world, &db, OTHER, FAR_ASIDE);
    run(&mut world, &db, UNTOUCHABLE_TICKS);
    assert!(!world.pool.exists[ENEMY] && !world.pool.exists[OTHER]);
}

/// It takes the HP, but whoever nobody can hit does not fall. The ticks before it count as well.
#[test]
fn an_enemy_without_hp_after_f9_goes_too() {
    let db = synthetic_db();
    let mut world = stage_with(&db, FAR_ABOVE);
    run(&mut world, &db, 100);
    press_f9(&mut world, &db);
    assert_eq!(world.pool.slots[ENEMY].hp, 0);
    let left = UNTOUCHABLE_TICKS - count(&world);
    assert!(left < UNTOUCHABLE_TICKS - 100);
    run(&mut world, &db, left - 1);
    assert!(world.pool.exists[ENEMY]);
    run(&mut world, &db, 1);
    assert!(!world.pool.exists[ENEMY]);
}

/// Like an enemy that lies.
#[test]
fn an_enemy_that_was_to_join_joins_and_another_life_is_used() {
    let db = synthetic_db();
    let mut world = stage_with(&db, FAR_ABOVE);
    let enemy = &mut world.pool.slots[ENEMY];
    (enemy.join_hp, enemy.join_reserve) = (80, 2);
    run(&mut world, &db, UNTOUCHABLE_TICKS);
    let ally = &world.pool.slots[ENEMY];
    assert_eq!((ally.team, ally.hp, ally.reserve), (1, 80, 2));

    let mut world = stage_with(&db, FAR_ABOVE);
    world.pool.slots[ENEMY].reserve = 2;
    run(&mut world, &db, UNTOUCHABLE_TICKS);
    let enemy = &world.pool.slots[ENEMY];
    assert_eq!((enemy.team, enemy.hp, enemy.reserve), (5, 10_000, 1));
}

#[test]
fn only_an_enemy_whose_body_is_far_away_is_counted() {
    let db = synthetic_db();
    type Setup = fn(&mut Object);
    let cases: [(&str, u32, Setup); 7] = [
        ("can be hit", STAND, |_| ()),
        ("one of its bodies can be hit", TWO, |_| ()),
        ("hidden next to its picture", HIDDEN, |_| ()),
        ("without a body", NOBODY, |_| ()),
        ("lies defeated", LYING, |o| o.hp = 0),
        ("an ally", FAR_ABOVE, |o| o.team = 1),
        ("on nobody's side", FAR_ABOVE, |o| o.team = 0),
    ];
    for (who, frame, setup) in cases {
        let mut world = stage_with(&db, frame);
        setup(&mut world.pool.slots[ENEMY]);
        run(&mut world, &db, 3);
        assert_eq!(count(&world), 0, "{who}");
    }

    let mut versus = stage_with(&db, FAR_ABOVE);
    versus.mode = GameMode::Vs;
    run(&mut versus, &db, 3);
    assert_eq!(count(&versus), 0);

    // A seat of the players.
    let mut world = stage_with(&db, STAND);
    put_enemy(&mut world, &db, 1, FAR_ABOVE);
    run(&mut world, &db, 3);
    assert_eq!(world.pool.slots[1].untouchable.0, 0);
}

/// A boss may be meant to wait until the others are defeated.
#[test]
fn the_count_stands_still_while_there_is_somebody_else_to_defeat() {
    let db = synthetic_db();
    let mut world = stage_with(&db, FAR_ABOVE);
    run(&mut world, &db, 100);
    assert_eq!(count(&world), 100);
    for frame in [STAND, NOBODY] {
        put_enemy(&mut world, &db, OTHER, frame);
        run(&mut world, &db, 2 * UNTOUCHABLE_TICKS);
        assert_eq!(count(&world), 100, "{frame}");
    }
    world.pool.exists[OTHER] = false;
    run(&mut world, &db, 50);
    assert_eq!(count(&world), 150);
    // Allies of the player do not matter.
    put_enemy(&mut world, &db, OTHER, STAND);
    world.pool.slots[OTHER].team = 1;
    run(&mut world, &db, 50);
    assert_eq!(count(&world), 200);
}

#[test]
fn the_count_starts_over_when_the_enemy_can_be_hit_and_with_every_new_enemy() {
    let db = synthetic_db();
    let mut world = stage_with(&db, FAR_ABOVE);
    run(&mut world, &db, UNTOUCHABLE_TICKS - 1);
    world.pool.slots[ENEMY].frame_id1 = STAND;
    run(&mut world, &db, 1);
    assert_eq!(count(&world), 0);
    world.pool.slots[ENEMY].frame_id1 = FAR_ABOVE;
    run(&mut world, &db, UNTOUCHABLE_TICKS - 1);
    assert!(world.pool.exists[ENEMY]);

    // The next one of a queue takes over the slot in the tick in which the last one left it.
    put_enemy(&mut world, &db, ENEMY, FAR_ABOVE);
    run(&mut world, &db, UNTOUCHABLE_TICKS - 1);
    assert!(world.pool.exists[ENEMY]);
}

/// Both sides of a match see the enemy go in the same tick, also after one of them has rolled back.
#[test]
fn a_snapshot_keeps_the_count() {
    let db = synthetic_db();
    let mut world = stage_with(&db, FAR_ABOVE);
    run(&mut world, &db, UNTOUCHABLE_TICKS - 4);
    // Left over from another match.
    let mut snapshot = stage_with(&db, STAND);
    snapshot.copy_from(&world);
    let timeline = |world: &mut WorldState| -> Vec<(bool, u64)> {
        let tick = |_| {
            run(world, &db, 1);
            (world.pool.exists[ENEMY], world.state_hash64())
        };
        (0..8).map(tick).collect()
    };
    let first = timeline(&mut world);
    assert_eq!(first.iter().filter(|(here, _)| *here).count(), 3);
    world.copy_from(&snapshot);
    assert_eq!(timeline(&mut world), first);

    // A machine that has lost count is found out before the enemy goes.
    let mut other = snapshot.clone();
    other.pool.slots[ENEMY].untouchable.0 -= 1;
    assert_ne!(other.state_hash64(), snapshot.state_hash64());
}

/// How a phase with Kate's Articuno goes.
#[derive(Debug)]
struct Articuno {
    /// The ticks from the start of the phase until it is gone, up to twice the limit.
    stays: u32,
    /// The highest count on the way.
    count: u16,
    /// Whether something hit it.
    was_hit: bool,
}

/// Plays a phase with it from the start. A player stands aside, never dies, and is `blinking` all the
/// time or not at all. Everybody else is gone, but not who comes on later. The player presses F9
/// after `f9` ticks.
fn articuno(
    edition: Edition,
    (stage, phase): (u32, u32),
    blinking: bool,
    f9: Option<u32>,
) -> Articuno {
    let db = DistDir::locate().load_edition_db(edition);
    let mut world = WorldState::new(edition);
    world.reset_match();
    world.mode = GameMode::Stage;
    let background = stage as usize / 10 + 1;
    world.set_background(&db.backgrounds[background], background);
    assert!(world.spawn_fighter(&db, 0, 1, 1, 600, 400, true));
    world.start_stage(stage);
    let runtime = &mut world.stage_runtime;
    (runtime.current_phase, runtime.phase_spawned) = (phase - 1, true);
    runtime.phase_clear = true;
    world.step_frame(&db, &FrameInput::default());
    let is_articuno = |world: &WorldState, slot: usize| {
        let object = &world.pool.slots[slot];
        world.pool.exists[slot] && object.team == 5 && (320..386).contains(&object.frame_id1)
    };
    let enemies = ENEMY..world.pool.slots.len();
    let boss = (enemies.clone().find(|&slot| is_articuno(&world, slot))).expect("comes on");
    for slot in enemies {
        let object = &world.pool.slots[slot];
        let is_character = (db.file(object.file_idx)).is_some_and(|file| file.obj_type == 0);
        if slot != boss && object.team == 5 && is_character {
            world.pool.exists[slot] = false;
        }
    }
    let mut full = world.pool.slots[boss].hp;
    let mut seen = Articuno {
        stays: 0,
        count: 0,
        was_hit: false,
    };
    while seen.stays < 2 * u32::from(UNTOUCHABLE_TICKS) && world.pool.exists[boss] {
        assert_eq!(world.stage_runtime.current_phase, phase);
        if f9 == Some(seen.stays) {
            press_f9(&mut world, &db);
            full = 0;
        }
        let enemy = &world.pool.slots[boss];
        seen.count = seen.count.max(enemy.untouchable.0);
        seen.was_hit |= enemy.hp != full || !(320..386).contains(&enemy.frame_id1);
        let player = &mut world.pool.slots[0];
        (player.hp, player.dark_hp) = (500, 500);
        player.blink_time = if blinking {
            100
        } else {
            player.blink_time.min(0)
        };
        world.step_frame(&db, &FrameInput::default());
        seen.stays += 1;
    }
    seen
}

/// Kate's second edition 5-7. While the player blinks, Dragonite has nobody to hit on its way in and
/// lands too early. Only once does it come.
#[test]
#[ignore = "needs the real game data in dist/"]
fn articuno_goes_when_dragonite_has_missed_it() {
    // F9 takes the HP of Articuno, but does not bring it down.
    for f9 in [None, Some(1200)] {
        let missed = articuno(Edition::Kate2, (46, 2), true, f9);
        println!("F9 at {f9:?}: {missed:?}");
        assert!(!missed.was_hit, "{f9:?} {missed:?}");
        let limit = u32::from(UNTOUCHABLE_TICKS);
        // Dragonite was there for a while, and the count waited for it.
        assert!(
            (limit..limit + 150).contains(&missed.stays),
            "{f9:?} {missed:?}"
        );
    }
}

/// The limit does not take the blow away from Dragonite.
#[test]
#[ignore = "needs the real game data in dist/"]
fn articuno_is_defeated_by_dragonite_long_before_the_limit() {
    for (edition, phase, f9) in [
        (Edition::Kate2, (46, 2), None),
        (Edition::Kate2, (46, 2), Some(300)),
        (Edition::Kate3, (20, 50), None),
    ] {
        let hit = articuno(edition, phase, false, f9);
        println!("{edition:?} F9 at {f9:?}: {hit:?}");
        assert!(hit.was_hit, "{edition:?} {f9:?} {hit:?}");
        assert!(
            hit.count < UNTOUCHABLE_TICKS / 3 * 2,
            "{edition:?} {f9:?} {hit:?}"
        );
    }
}

/// Everybody who could come on as an enemy, put into every frame that counts. Nobody but these is
/// still in such frames after 900 ticks, so the limit takes no other enemy away from the players.
///
/// The one in NTSD is an illusion of Itachi, who cannot be seen. It vanishes when a signal comes, as
/// with `LOST_SIGNAL_TICKS`, and otherwise hangs the stage just like Articuno. Yamato stands on the
/// post he put up, which holds him (417, `vaction: 17`), and gets down with a key. Nobody without HP
/// presses one, and to whoever owes MP it does nothing. Owing MP keeps Kiba running as a dog as well.
/// As enemies both only come on without HP, and so do neither.
#[test]
#[ignore = "needs the real game data in dist/"]
fn nobody_else_stays_where_no_hit_gets() {
    const LONG: u16 = 900;
    /// The HP, the most it can have, and the MP: before F9, after it, of those who come on without
    /// HP, and of those who owe as much MP as an enemy can make them. In NTSD some hits take 45 (201),
    /// and whoever owes no more than that pays once more.
    const WITH: [(i32, i32, i32); 4] = [
        (10_000, 10_000, 500),
        (0, 10_000, 500),
        (0, 0, 500),
        (10_000, 10_000, -90),
    ];
    let mut stay = Vec::new();
    for edition in Edition::ALL {
        let db = DistDir::locate().load_edition_db(edition);
        for (index, file) in (0..).zip(&db.files).filter(|(_, file)| file.obj_type == 0) {
            let frames = (0..400).filter(|&frame| file.frames.is_present(frame));
            for (frame, with) in frames.flat_map(|frame| WITH.map(|with| (frame, with))) {
                let mut world = WorldState::new(edition);
                world.mode = GameMode::Stage;
                world.set_background(&db.backgrounds[1], 1);
                assert!(world.spawn_fighter(&db, 0, 1, 1, 400, 420, true));
                // Nobody else comes on.
                world.stage_runtime.phase_spawned = true;
                put_enemy(&mut world, &db, ENEMY, frame as u32);
                let enemy = &mut world.pool.slots[ENEMY];
                enemy.file_idx = FileIdx(index);
                (enemy.hp, enemy.max_hp, enemy.mp) = with;
                enemy.dark_hp = enemy.max_hp;
                if (file.frames.get(frame as usize)).is_some_and(|frame| frame.state == 12) {
                    // Nobody falls on the ground.
                    (enemy.y, enemy.y_position) = (-60, -60.0);
                }
                for _ in 0..LONG {
                    let player = &mut world.pool.slots[0];
                    (player.hp, player.dark_hp) = (500, 500);
                    run(&mut world, &db, 1);
                    if count(&world) == 0 {
                        break;
                    }
                }
                if count(&world) > 0 {
                    stay.push((edition, file.id, frame, with));
                }
            }
        }
    }
    let articuno = |edition| {
        let flying = [320..=335, 340..=355, 360..=367, 370..=385];
        (flying.into_iter().flatten())
            .flat_map(move |frame| WITH.map(|with| (edition, 99, frame, with)))
    };
    let mut expected: Vec<_> = articuno(Edition::Kate2).collect();
    expected.extend(articuno(Edition::Kate3));
    let [full, after_f9, never, in_debt] = WITH;
    expected.push((Edition::Ntsd, 13, 17, after_f9));
    expected.push((Edition::Ntsd, 13, 17, never));
    expected.push((Edition::Ntsd, 13, 17, in_debt));
    expected.extend([319, 320, 324].map(|frame| (Edition::Ntsd, 12, frame, in_debt)));
    expected.push((Edition::Ntsd, 9, 389, full));
    expected.push((Edition::Ntsd, 9, 389, in_debt));
    assert_eq!(stay, expected);

    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    let phases = db.stages.stages.values().flat_map(|stage| &stage.phases);
    let enemies = phases.flat_map(|phase| &phase.enemies);
    let mut both: Vec<_> = (enemies.filter(|enemy| [12, 13].contains(&enemy.id)))
        .map(|enemy| (enemy.id, enemy.hp))
        .collect();
    both.sort_unstable();
    assert_eq!(
        both,
        [(12, 0), (13, 0)],
        "Kiba and Yamato come on without HP"
    );
}
