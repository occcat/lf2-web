//! NTSD hides whoever a grab holds by putting the catch point far above the screen (`y: -999`), and
//! brings them back down before the blow. The original just takes the victim along (`0x004187B0`).

use lf2_core::{Edition, GameMode, FACING_LEFT};
use lf2_data::AssetDb;
use lf2_gameplay::{FrameInput, WorldState};
use lf2_testkit::dist::DistDir;

const ROCK_LEE: u32 = 7;
const CHIYO: u32 = 8;
const GAARA: u32 = 16;
const STANDING: u32 = 0;
const LYING: u32 = 230;
const START_X: i32 = 1200;
/// Frames below this one are standing and walking.
const ON_FEET: u32 = 12;

/// Keys held from a tick on, by letter: `U D L R` for the directions, `A J` and `G` for defend.
type Keys<'a> = &'a [(usize, &'a str)];

const DOWN_ATTACK: Keys = &[(2, "G"), (4, ""), (5, "D"), (7, ""), (8, "A"), (10, "")];
const UP_JUMP: Keys = &[(2, "G"), (4, ""), (5, "U"), (7, ""), (8, "J"), (10, "")];
const DOWN_JUMP_THEN_UP_JUMP: Keys = &[
    (2, "G"),
    (4, ""),
    (5, "D"),
    (7, ""),
    (8, "J"),
    (10, ""),
    (16, "G"),
    (18, ""),
    (19, "U"),
    (21, ""),
    (22, "J"),
    (24, ""),
];
/// A punch, then defend while the fist is out.
const PUNCH_DEFEND: Keys = &[(2, "A"), (4, ""), (5, "G"), (7, "")];

/// What a move does to whoever is on the other end.
#[derive(Debug, PartialEq)]
struct Outcome {
    /// Hp taken and given, natural recovery left out.
    damage: i32,
    healing: i32,
    /// The highest it gets.
    top: i32,
    /// The tick it is back on its feet after that.
    up: Option<usize>,
}

fn play(
    db: &AssetDb,
    fighter: u32,
    keys: Keys,
    (victim, team, frame, hp): (u32, u32, u32, i32),
    distance: i32,
) -> Outcome {
    let mut world = WorldState::new(db.edition);
    world.mode = GameMode::Vs;
    let mut arena = db.backgrounds[0].clone();
    (arena.width, arena.zboundary_min, arena.zboundary_max) = (2400, 300, 500);
    world.set_background(&arena, 0);
    assert!(world.spawn_fighter(db, 0, fighter, 1, START_X, 400, true));
    assert!(world.spawn_fighter(db, 1, victim, team, START_X + distance, 400, true));
    let other = &mut world.pool.slots[1];
    (other.facing, other.frame_id1, other.hp) = (FACING_LEFT, frame, hp);

    let mut input = FrameInput::default();
    let mut outcome = Outcome {
        damage: 0,
        healing: 0,
        top: 0,
        up: None,
    };
    let mut last = hp;
    for tick in 1..=300 {
        for (_, held) in keys.iter().filter(|(at, _)| *at == tick) {
            let pad = input.slot_inputs[0].get_or_insert_with(Default::default);
            let holds = |key| held.contains(key);
            (pad.up, pad.down, pad.left, pad.right) =
                (holds('U'), holds('D'), holds('L'), holds('R'));
            (pad.attack, pad.jump, pad.defend) = (holds('A'), holds('J'), holds('G'));
        }
        world.step_frame(db, &input);
        let other = &world.pool.slots[1];
        match other.hp - last {
            0 | 1 => {}
            change if change < 0 => outcome.damage -= change,
            change => outcome.healing += change,
        }
        last = other.hp;
        if other.y < outcome.top {
            (outcome.top, outcome.up) = (other.y, None);
        } else if outcome.top < -100 && other.frame_id1 < ON_FEET {
            outcome.up.get_or_insert(tick);
        }
    }
    outcome
}

/// The expected values of these tests come from the original's battle loop playing the same keys.
///
/// Run via: `cargo test -p lf2-gameplay --release --test hidden_victims -- --ignored`
#[test]
#[ignore = "needs the real game data in dist/"]
fn blows_land_after_the_victim_was_hidden() {
    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    // The last column is the tick each of the three victims stands again.
    let moves = [
        (
            "Lee",
            ROCK_LEE,
            DOWN_ATTACK,
            140,
            120,
            -1318,
            [130, 130, 110].map(Some),
        ),
        (
            "sand coffin",
            GAARA,
            UP_JUMP,
            200,
            145,
            -1148,
            [94, 94, 66].map(Some),
        ),
        (
            "sand hell",
            GAARA,
            DOWN_JUMP_THEN_UP_JUMP,
            200,
            500,
            -1148,
            [None; 3],
        ),
    ];
    for (name, fighter, keys, distance, damage, top, up) in moves {
        for (victim, up) in [1, 3, 6].into_iter().zip(up) {
            let expected = Outcome {
                damage,
                healing: 0,
                top,
                up,
            };
            let target = (victim, 2, STANDING, 500);
            let outcome = play(&db, fighter, keys, target, distance);
            assert_eq!(outcome, expected, "{name} against {victim}");
        }
    }
}

/// What gives the life waits where the victim is hidden, so it has to get there.
#[test]
#[ignore = "needs the real game data in dist/"]
fn chiyo_brings_the_fallen_back_to_their_feet() {
    let db = DistDir::locate().load_edition_db(Edition::Ntsd);
    for fallen in [1, 3, 6] {
        for team in [1, 2] {
            let expected = Outcome {
                damage: 0,
                healing: 150,
                top: -540,
                up: Some(95),
            };
            let target = (fallen, team, LYING, 0);
            let outcome = play(&db, CHIYO, PUNCH_DEFEND, target, 30);
            assert_eq!(outcome, expected, "{fallen} of team {team}");
        }
    }
}
