//! The open chest of Kate's editions (300) heals whoever is next to it with light blows. They must not
//! keep anybody from acting for good, see `docs/original-parity.md`.

use lf2_core::{Edition, GameMode, MemoryVfs, STATE_DIZZY};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, Object, WorldState};
use lf2_testkit::dist::DistDir;

const PLAYER: usize = 0;
const BOX: usize = 25;
const FIGHTER: u32 = 1;
const CHEST: u32 = 300;
/// A ball that heals with the same blows, like those of Kate's John.
const HEALING_BALL: u32 = 200;
/// A chest that hurts.
const CURSED_CHEST: u32 = 301;
const STANDING: u32 = 0;
const STAGGERED: u32 = 220;
const ON_GUARD: u32 = 110;
const DAZED: u32 = 226;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 200 type: 3 file: data\\ball.dat\n\
          id: 300 type: 5 file: data\\criminal.dat\n\
          id: 301 type: 5 file: data\\cursed.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
            .to_vec(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    let mut text = "<bmp_begin>\nname: fighter\n<bmp_end>\n".to_string();
    for (id, state, wait, next) in [
        (STANDING, 0, 3, STANDING),
        (ON_GUARD, 7, 12, 999),
        (111, 7, 1, ON_GUARD),
        (180, 12, 3, 0),
        (186, 12, 3, 0),
        (220, 11, 2, 221),
        (221, 11, 3, 999),
        (222, 11, 2, 223),
        (223, 11, 3, 999),
        (224, 11, 2, 225),
        (225, 11, 3, 999),
        (DAZED, STATE_DIZZY, 6, 227),
        (227, STATE_DIZZY, 6, 228),
        (228, STATE_DIZZY, 6, 229),
        (229, STATE_DIZZY, 6, 999),
    ] {
        text += &format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} centerx: 40 \
             centery: 79 bdy: kind: 0 x: 10 y: 10 w: 60 h: 65 bdy_end: <frame_end>\n"
        );
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(text.as_bytes()));
    for (file, injury) in [("ball", -7), ("criminal", -7), ("cursed", 7)] {
        let text = format!(
            "<bmp_begin>\nname: {file}\n<bmp_end>\n\
             <frame> 106 open pic: 0 state: 18 wait: 300 next: 106 centerx: 40 centery: 79 \
             itr: kind: 0 x: 10 y: 10 w: 60 h: 65 fall: 1 vrest: 10 arest: 12 injury: {injury} \
             itr_end: <frame_end>\n"
        );
        vfs.write_file(&format!("data/{file}.dat"), encrypt_dat(text.as_bytes()));
    }
    AssetDb::load_from_vfs(Edition::Kate3, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// `fighter` in `frame` at 600, with an open chest or the like at `at`.
fn beside(db: &AssetDb, fighter: u32, frame: u32, id: u32, at: i32) -> WorldState {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, PLAYER, fighter, 1, 600, 420, true));
    let player = &mut world.pool.slots[PLAYER];
    (player.hp, player.max_hp, player.dark_hp, player.blink_time) = (100, 500, 500, 0);
    if frame == DAZED {
        // Right after the blow it is 60, and one more of any kind would knock them down.
        player.fall = 59;
    }
    show(player, frame);
    open(&mut world, db, BOX, id, at);
    world
}

fn show(object: &mut Object, frame: u32) {
    (object.frame_id1, object.frame_id2) = (frame, frame);
    (object.frame_id3, object.frame_id4) = (frame, frame);
}

/// Puts an open chest or the like into `slot`. It touches the player in the next tick.
fn open(world: &mut WorldState, db: &AssetDb, slot: usize, id: u32, at: i32) {
    let chest = &mut world.pool.slots[slot];
    chest.reset();
    chest.file_idx = db.file_idx_by_id(id).expect("known id");
    (chest.team, chest.owner, chest.hp) = (1, slot as i32, 500);
    (chest.x, chest.x_position, chest.z, chest.z_position) = (at, f64::from(at), 420, 420.0);
    show(chest, 106);
    world.pool.exists[slot] = true;
}

fn state(world: &WorldState, db: &AssetDb) -> u32 {
    let player = &world.pool.slots[PLAYER];
    let file = db.file(player.file_idx).expect("the player's file");
    file.frames
        .get(player.frame_id1 as usize)
        .map_or(0, |frame| frame.state)
}

/// The tick in which the player is no longer dazed, and how often they were healed or hurt by then.
fn end_of_daze(id: u32) -> (Option<u32>, u32) {
    let db = synthetic_db();
    let mut world = beside(&db, FIGHTER, DAZED, id, 600);
    let mut blows = 0;
    let end = (1..600).find(|_| {
        world.pool.slots[PLAYER].hp = 100;
        world.step_frame(&db, &FrameInput::default());
        blows += u32::from((world.pool.slots[PLAYER].hp - 100).abs() > 1);
        state(&world, &db) != STATE_DIZZY
    });
    (end, blows)
}

#[test]
fn the_chest_heals_somebody_dazed_and_lets_the_daze_end() {
    let (end, blows) = end_of_daze(CHEST);
    // 28 ticks, and the short pause of each blow.
    assert!(end.is_some_and(|tick| tick < 50), "{end:?}");
    assert!(blows >= 2, "healed only {blows} times");
}

#[test]
fn every_other_blow_starts_a_daze_over_as_before() {
    for id in [HEALING_BALL, CURSED_CHEST] {
        let (end, blows) = end_of_daze(id);
        assert_eq!(end, None, "{id}");
        assert!(blows > 10, "{id} struck only {blows} times");
    }
}

/// In which tick a stagger ends between two things that touch the player every 15 ticks, the second one
/// six ticks after the first.
fn end_of_stagger(id: u32) -> Option<u32> {
    let db = synthetic_db();
    let mut world = beside(&db, FIGHTER, STAGGERED, id, 600);
    world.pool.slots[PLAYER].fall = 20;
    (1..600).find(|&tick| {
        if tick == 7 {
            open(&mut world, &db, BOX + 1, id, 600);
        }
        world.pool.slots[PLAYER].hp = 100;
        world.step_frame(&db, &FrameInput::default());
        state(&world, &db) == 0
    })
}

#[test]
fn a_stagger_between_two_chests_ends() {
    let end = end_of_stagger(CHEST);
    assert!(end.is_some_and(|tick| tick < 15), "{end:?}");
    for id in [HEALING_BALL, CURSED_CHEST] {
        assert_eq!(end_of_stagger(id), None, "{id}");
    }
}

/// A guard lasts 13 ticks. A blow that it wards off starts it over after a pause of five.
#[test]
fn a_guard_at_the_chest_ends() {
    let db = synthetic_db();
    let end = |id| {
        let mut world = beside(&db, FIGHTER, ON_GUARD, id, 600);
        world.pool.slots[PLAYER].facing = 1;
        (1..600).find(|_| {
            world.step_frame(&db, &FrameInput::default());
            state(&world, &db) != 7
        })
    };
    assert!(end(CHEST).is_some_and(|tick| tick < 20), "{:?}", end(CHEST));
    assert_eq!(end(HEALING_BALL), None);
}

#[test]
fn the_chest_still_staggers_and_dazes_somebody_who_is_not_dazed() {
    let db = synthetic_db();
    for (fall, frame, after) in [(0, 220, 20), (30, 224, 40), (50, DAZED, 60)] {
        let mut world = beside(&db, FIGHTER, STANDING, CHEST, 600);
        world.pool.slots[PLAYER].fall = fall;
        world.step_frame(&db, &FrameInput::default());
        let player = &world.pool.slots[PLAYER];
        assert_eq!((player.frame_id1, player.fall), (frame, after), "{fall}");
        assert_eq!(player.hp, 107);
    }
}

#[test]
fn the_chest_knocks_down_who_is_dazed_without_hp() {
    let db = synthetic_db();
    let mut world = beside(&db, FIGHTER, DAZED, CHEST, 600);
    world.pool.slots[PLAYER].hp = -20;
    world.step_frame(&db, &FrameInput::default());
    assert!(matches!(world.pool.slots[PLAYER].frame_id1, 180 | 186));
}

/// After how many ticks somebody who holds right is gone, with a chest from each of these ticks on.
fn way_out(db: &AssetDb, id: u32, frame: u32, facing: u8, chests: &[u32]) -> Option<u32> {
    let mut world = beside(db, id, frame, CHEST, 600);
    world.pool.exists[BOX] = false;
    let player = &mut world.pool.slots[PLAYER];
    (player.facing, player.hp) = (facing, 500);
    (1..1500).find(|&tick| {
        for (n, _) in chests.iter().enumerate().filter(|(_, &at)| at == tick) {
            open(&mut world, db, BOX + n, CHEST, 600);
        }
        let mut input = FrameInput::default();
        input.slot_inputs[0] = Some(InputState {
            right: true,
            ..Default::default()
        });
        world.step_frame(db, &input);
        !world.pool.exists[PLAYER] || (world.pool.slots[PLAYER].x - 600).abs() > 120
    })
}

/// Whoever gets away in some way without a chest also does so at one, and between two, which one stage
/// has: from every frame, and for the usual ones with the chests at every distance in time.
#[test]
#[ignore = "needs the real game data in dist/"]
fn every_fighter_of_kate_gets_away_from_the_chests() {
    let dist = DistDir::locate();
    let one_edition = |edition: Edition| {
        let db = dist.load_edition_db(edition);
        let (mut tried, mut slowest) = (0, (0, 0, 0));
        // Some only play a part in a story, and cannot walk.
        let fighters = db.files.iter().filter(|file| file.obj_type == 0);
        for file in fighters.filter(|file| file.walking_speed > 0.0) {
            for frame in (0..400).filter(|&id| !file.frames.is_blank(id as usize)) {
                let usual = matches!(frame, STANDING | ON_GUARD | 112 | STAGGERED | 222 | DAZED);
                let mut sets = vec![vec![1], vec![1, 7]];
                if usual {
                    sets.extend((1..=15).map(|second| vec![1, second]));
                }
                for facing in [0, 1] {
                    // Some hover until they have no mana left, or somebody presses a key.
                    if way_out(&db, file.id, frame, facing, &[]).is_none_or(|tick| tick > 500) {
                        continue;
                    }
                    for set in &sets {
                        tried += 1;
                        let who = format!("{edition:?} {} from {frame}, {set:?}", file.id);
                        let away = way_out(&db, file.id, frame, facing, set);
                        let away = away.unwrap_or_else(|| panic!("{who} is still there"));
                        slowest = slowest.max((away, file.id, frame));
                    }
                }
            }
        }
        println!("{edition:?}: {tried} ways out, slowest {slowest:?}");
        assert!(tried > 20_000, "{edition:?}: {tried}");
    };
    std::thread::scope(|scope| {
        for edition in [Edition::Kate1, Edition::Kate2, Edition::Kate3] {
            scope.spawn(move || one_edition(edition));
        }
    });
}
