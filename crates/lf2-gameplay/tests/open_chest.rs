//! An open chest of Kate's editions (300) touches whoever is next to it with light blows. Some heal, some
//! are traps and hurt. They must not keep anybody from acting for good, see `docs/original-parity.md`.

use lf2_core::{Edition, GameMode, MemoryVfs, STATE_DIZZY};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, InputState, Object, WorldState};
use lf2_testkit::dist::DistDir;

const PLAYER: usize = 0;
const BOX: usize = 25;
const FIGHTER: u32 = 1;
/// Knight, whose armour wards off light blows in whatever he does.
const KNIGHT: u32 = 37;
/// Object and frame.
type Source = (u32, u32);
const CHEST: Source = (300, 106);
const TRAP: Source = (300, 139);
/// A ball that heals with the same blows, like those of Kate's John, and one that hurts.
const HEALING_BALL: Source = (200, 106);
const HURTING_BALL: Source = (200, 139);
/// What Tobi of NTSD does, who is an object of the type of a chest.
const HEAVY_BLOW: Source = (300, 326);
const STANDING: u32 = 0;
const STAGGERED: u32 = 220;
const ON_GUARD: u32 = 110;
const DAZED: u32 = 226;
const LONG_MOVE: u32 = 270;
const HOLDING: u32 = 121;
const HELD: u32 = 132;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 37 type: 0 file: data\\fighter.dat\n\
          id: 200 type: 3 file: data\\ball.dat\n\
          id: 300 type: 5 file: data\\criminal.dat\n<object_end>\n\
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
        (LONG_MOVE, 3, 10, 999),
        (HOLDING, 9, 3, HOLDING),
        (HELD, 10, 3, HELD),
    ] {
        let hold = match id {
            HOLDING => "cpoint: kind: 1 x: 50 y: 60 vaction: 132 hurtable: 1 cpoint_end:",
            HELD => "cpoint: kind: 2 x: 40 y: 60 cpoint_end:",
            _ => "",
        };
        text += &format!(
            "<frame> {id} f pic: 0 state: {state} wait: {wait} next: {next} centerx: 40 \
             centery: 79 {hold} bdy: kind: 0 x: 10 y: 10 w: 60 h: 65 bdy_end: <frame_end>\n"
        );
    }
    vfs.write_file("data/fighter.dat", encrypt_dat(text.as_bytes()));
    for file in ["ball", "criminal"] {
        let mut text = format!("<bmp_begin>\nname: {file}\n<bmp_end>\n");
        for (id, injury, fall) in [(106, -7, 1), (139, 7, 1), (326, 25, 100)] {
            text += &format!(
                "<frame> {id} open pic: 0 state: 18 wait: 300 next: {id} centerx: 40 centery: 79 \
                 itr: kind: 0 x: 10 y: 10 w: 60 h: 65 fall: {fall} vrest: 10 arest: 12 \
                 injury: {injury} itr_end: <frame_end>\n"
            );
        }
        vfs.write_file(&format!("data/{file}.dat"), encrypt_dat(text.as_bytes()));
    }
    AssetDb::load_from_vfs(Edition::Kate3, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// `fighter` in `frame`, with an open chest or the like at the same spot.
fn beside(db: &AssetDb, fighter: u32, frame: u32, source: Source) -> WorldState {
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
    open(&mut world, db, BOX, source);
    world
}

fn show(object: &mut Object, frame: u32) {
    (object.frame_id1, object.frame_id2) = (frame, frame);
    (object.frame_id3, object.frame_id4) = (frame, frame);
}

/// Puts an open chest or the like into `slot`. It touches the player in the next tick.
fn open(world: &mut WorldState, db: &AssetDb, slot: usize, (id, frame): Source) {
    let chest = &mut world.pool.slots[slot];
    chest.reset();
    chest.file_idx = db.file_idx_by_id(id).expect("known id");
    (chest.team, chest.owner, chest.hp) = (1, slot as i32, 500);
    (chest.x, chest.x_position, chest.z, chest.z_position) = (600, 600.0, 420, 420.0);
    show(chest, frame);
    world.pool.exists[slot] = true;
}

/// How much HP blows took from the player. Below zero they healed.
fn lost(world: &WorldState) -> i32 {
    world.pool.slots[PLAYER].hp_lost as i32
}

fn state(world: &WorldState, db: &AssetDb) -> u32 {
    let player = &world.pool.slots[PLAYER];
    let file = db.file(player.file_idx).expect("the player's file");
    file.frames
        .get(player.frame_id1 as usize)
        .map_or(0, |frame| frame.state)
}

/// The tick in which the player is no longer dazed, and how much HP the touches took by then.
fn end_of_daze(source: Source) -> (Option<u32>, i32) {
    let db = synthetic_db();
    let mut world = beside(&db, FIGHTER, DAZED, source);
    let end = (1..600).find(|_| {
        world.pool.slots[PLAYER].hp = 100;
        world.step_frame(&db, &FrameInput::default());
        state(&world, &db) != STATE_DIZZY
    });
    (end, lost(&world))
}

#[test]
fn a_daze_at_a_chest_ends_and_the_chest_still_heals_or_hurts() {
    for (source, per_touch) in [(CHEST, -7), (TRAP, 7)] {
        let (end, lost) = end_of_daze(source);
        // 28 ticks, and the short pause of each touch.
        assert!(end.is_some_and(|tick| tick < 50), "{source:?}: {end:?}");
        let touches = (lost / per_touch, lost % per_touch);
        assert_eq!(touches, (2, 0), "{source:?}");
    }
}

#[test]
fn every_other_blow_starts_a_daze_over_as_before() {
    for source in [HEALING_BALL, HURTING_BALL] {
        let (end, lost) = end_of_daze(source);
        assert_eq!(end, None, "{source:?}");
        assert!(lost.abs() > 70, "{source:?}: only {lost} HP");
    }
}

/// In which tick a daze or a stagger ends between two things at one spot that touch the player every 15
/// ticks, the second one `gap` ticks after the first.
fn end_between(frame: u32, sources: [Source; 2], gap: u32) -> Option<u32> {
    let db = synthetic_db();
    let mut world = beside(&db, FIGHTER, frame, sources[0]);
    if frame == STAGGERED {
        world.pool.slots[PLAYER].fall = 20;
    }
    let before = state(&world, &db);
    (1..600).find(|&tick| {
        if tick == gap + 1 {
            open(&mut world, &db, BOX + 1, sources[1]);
        }
        world.pool.slots[PLAYER].hp = 100;
        world.step_frame(&db, &FrameInput::default());
        state(&world, &db) != before
    })
}

/// Some stages put two at one spot. One that heals and a trap would keep people for good: what one gives
/// the other takes.
#[test]
fn a_daze_and_a_stagger_between_two_chests_end() {
    for pair in [[CHEST, CHEST], [CHEST, TRAP], [TRAP, CHEST], [TRAP, TRAP]] {
        for gap in 0..15 {
            for (frame, most) in [(DAZED, 50), (STAGGERED, 15)] {
                let end = end_between(frame, pair, gap);
                let what = format!("{pair:?}, {gap} ticks apart, from {frame}: {end:?}");
                assert!(end.is_some_and(|tick| tick < most), "{what}");
            }
        }
    }
    for source in [HEALING_BALL, HURTING_BALL] {
        assert_eq!(
            end_between(STAGGERED, [source, source], 6),
            None,
            "{source:?}"
        );
    }
}

/// A guard lasts 13 ticks. A blow that it wards off starts it over after a pause of five.
#[test]
fn a_guard_at_a_chest_ends() {
    let db = synthetic_db();
    let end = |source| {
        let mut world = beside(&db, FIGHTER, ON_GUARD, source);
        world.pool.slots[PLAYER].facing = 1;
        let end = (1..600).find(|_| {
            world.step_frame(&db, &FrameInput::default());
            state(&world, &db) != 7
        });
        // It wards everything off that lasts, a trap too.
        assert_eq!(lost(&world), 0, "{source:?}");
        end
    };
    for source in [CHEST, TRAP] {
        let end = end(source);
        assert!(end.is_some_and(|tick| tick < 20), "{source:?}: {end:?}");
    }
    for source in [HEALING_BALL, HURTING_BALL] {
        assert_eq!(end(source), None, "{source:?}");
    }
}

/// A frame of eleven ticks. What the armour wards off starts it over too.
#[test]
fn a_long_move_in_armour_at_a_chest_ends() {
    let db = synthetic_db();
    let end = |source| {
        let mut world = beside(&db, KNIGHT, LONG_MOVE, source);
        (1..600).find(|_| {
            world.step_frame(&db, &FrameInput::default());
            world.pool.slots[PLAYER].frame_id1 != LONG_MOVE
        })
    };
    for source in [CHEST, TRAP] {
        let end = end(source);
        assert!(end.is_some_and(|tick| tick < 15), "{source:?}: {end:?}");
    }
    for source in [HEALING_BALL, HURTING_BALL] {
        assert_eq!(end(source), None, "{source:?}");
    }
}

/// They cannot go on with anything, and the pause may be what frees them.
#[test]
fn a_chest_still_shakes_somebody_in_armour_who_is_held() {
    let db = synthetic_db();
    let pause = |source, held: bool| {
        let mut world = beside(&db, KNIGHT, if held { HELD } else { LONG_MOVE }, source);
        if held {
            let holder = 1;
            assert!(world.spawn_fighter(&db, holder, FIGHTER, 2, 560, 420, false));
            show(&mut world.pool.slots[holder], HOLDING);
            world.pool.slots[holder].cpoint_catcher = PLAYER as i32;
            world.pool.slots[holder].cpoint_hold_timer = 300;
            world.pool.slots[PLAYER].cpoint_caught = holder as i32;
        }
        world.step_frame(&db, &FrameInput::default());
        world.pool.slots[PLAYER].shaking
    };
    for source in [CHEST, TRAP] {
        assert_eq!(pause(source, true), pause(HEALING_BALL, true), "{source:?}");
        assert!(pause(source, true) < 0, "{source:?}");
        assert_eq!(pause(source, false), 0, "{source:?}");
    }
}

#[test]
fn a_chest_still_staggers_and_dazes_somebody_who_is_not_dazed() {
    let db = synthetic_db();
    for (source, hp) in [(CHEST, 107), (TRAP, 93)] {
        for (fall, frame, after) in [(0, 220, 20), (30, 224, 40), (50, DAZED, 60)] {
            let mut world = beside(&db, FIGHTER, STANDING, source);
            world.pool.slots[PLAYER].fall = fall;
            world.step_frame(&db, &FrameInput::default());
            let player = &world.pool.slots[PLAYER];
            assert_eq!((player.frame_id1, player.fall), (frame, after), "{fall}");
            assert_eq!(player.hp, hp);
        }
    }
}

/// Whoever is dazed is knocked down by what would do so anyway: the touch that takes the last HP, any one
/// without HP or right after the blow that dazed them, and by whatever is heavier.
#[test]
fn a_daze_at_a_chest_can_still_end_in_a_fall() {
    let db = synthetic_db();
    for (source, hp, fall, falls) in [
        (CHEST, -20, 59, true),
        (CHEST, 1, 59, false),
        (CHEST, 100, 60, true),
        (TRAP, 7, 59, true),
        (TRAP, 8, 59, false),
        (TRAP, 100, 60, true),
        (HEAVY_BLOW, 100, 41, true),
    ] {
        let mut world = beside(&db, FIGHTER, DAZED, source);
        (world.pool.slots[PLAYER].hp, world.pool.slots[PLAYER].fall) = (hp, fall);
        world.step_frame(&db, &FrameInput::default());
        let player = &world.pool.slots[PLAYER];
        let what = format!("{source:?} with {hp} HP and {fall}: {}", player.frame_id1);
        assert_eq!(matches!(player.frame_id1, 180 | 186), falls, "{what}");
        if !falls {
            // One more than before, and one less with every tick.
            assert_eq!(player.fall, fall, "{what}");
        }
    }
}

/// After how many ticks somebody who holds right is gone, with each of these open from some tick on.
fn way_out(db: &AssetDb, id: u32, frame: u32, facing: u8, chests: &[(u32, Source)]) -> Option<u32> {
    let mut world = beside(db, id, frame, CHEST);
    world.pool.exists[BOX] = false;
    let player = &mut world.pool.slots[PLAYER];
    (player.facing, player.hp) = (facing, 500);
    (1..1500).find(|&tick| {
        for (n, (_, chest)) in chests.iter().enumerate().filter(|(_, c)| c.0 == tick) {
            open(&mut world, db, BOX + n, *chest);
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

/// Whoever gets away in some way without a chest also does so at one, and between two, which some stages
/// have: from every frame, and for the usual ones with the chests at every distance in time.
#[test]
#[ignore = "needs the real game data in dist/"]
fn every_fighter_of_kate_gets_away_from_the_chests() {
    let dist = DistDir::locate();
    let one_edition = |edition: Edition| {
        let db = dist.load_edition_db(edition);
        // The first edition has no traps.
        let kinds: &[Source] = match edition {
            Edition::Kate1 => &[CHEST],
            _ => &[CHEST, TRAP],
        };
        let pairs = |second: u32| {
            let pairs = kinds
                .iter()
                .flat_map(|&a| kinds.iter().map(move |&b| (a, b)));
            pairs.map(move |(a, b)| vec![(1, a), (second, b)])
        };
        let mut sets: Vec<_> = kinds.iter().map(|&chest| vec![(1, chest)]).collect();
        sets.extend(pairs(7));
        let every: Vec<_> = (sets.iter().cloned())
            .chain((1..=15).flat_map(pairs))
            .collect();
        let (mut tried, mut slowest) = (0, (0, 0, 0));
        // Some only play a part in a story, and cannot walk.
        let fighters = db.files.iter().filter(|file| file.obj_type == 0);
        for file in fighters.filter(|file| file.walking_speed > 0.0) {
            for frame in (0..400).filter(|&id| !file.frames.is_blank(id as usize)) {
                let usual = matches!(frame, STANDING | ON_GUARD | 112 | STAGGERED | 222 | DAZED);
                for facing in [0, 1] {
                    // Some hover until they have no mana left, or somebody presses a key.
                    if way_out(&db, file.id, frame, facing, &[]).is_none_or(|tick| tick > 500) {
                        continue;
                    }
                    for set in if usual { &every } else { &sets } {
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
