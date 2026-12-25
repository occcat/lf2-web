//! What a computer decides to do, rule by rule, as in the original.

use lf2_core::{
    Edition, Lf2Prng, MemoryVfs, HENRY_DAT, HUNTER_DAT, JAN_DAT, RUDOLF_DAT, STATE_LYING,
    STATE_STANDING,
};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{ai_evaluate_character_special, ai_evaluate_dodge, WorldState};

const TARGET: u32 = 1;
const BANDIT: u32 = 30;
const FIGHTERS: [u32; 6] = [TARGET, BANDIT, HENRY_DAT, RUDOLF_DAT, HUNTER_DAT, JAN_DAT];
const COMPUTER: usize = 10;
const TRIES: usize = 600;
/// The normal difficulty.
const SKILL3: i32 = 3;

fn synthetic_db(edition: Edition) -> AssetDb {
    let mut vfs = MemoryVfs::new();
    let objects: String = FIGHTERS
        .iter()
        .map(|id| format!("id: {id} type: 0 file: data\\{id}.dat\n"))
        .collect();
    vfs.write_file(
        "data/data.txt",
        format!(
            "<object>\n{objects}<object_end>\n\
             <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
        )
        .into_bytes(),
    );
    vfs.write_file(
        "bg/arena.dat",
        encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 500\n"),
    );
    for id in FIGHTERS {
        let text = format!(
            "<bmp_begin>\nname: F{id}\n<bmp_end>\n<frame> 0 standing pic: 0 state: 0 wait: 3 \
             next: 0 centerx: 40 centery: 79 <frame_end>\n"
        );
        vfs.write_file(&format!("data/{id}.dat"), encrypt_dat(text.as_bytes()));
    }
    AssetDb::load_from_vfs(edition, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// How often the computer strikes at a target `distance` pixels to its right.
fn strikes(edition: Edition, id: u32, distance: i32, target_state: u32) -> usize {
    let db = synthetic_db(edition);
    let mut world = WorldState::new(edition);
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(&db, 0, id, 2, 400, 420, false));
    assert!(world.spawn_fighter(&db, 1, TARGET, 1, 400 + distance, 420, true));
    let mut rng = Lf2Prng::new();
    (0..TRIES)
        .filter(|_| {
            world.pool.slots[COMPUTER].click_attack = false;
            ai_evaluate_dodge(
                &mut world.pool,
                &db,
                &mut rng,
                1,
                COMPUTER,
                target_state as i32,
                0,
                0,
                SKILL3,
                5,
            );
            world.pool.slots[COMPUTER].click_attack
        })
        .count()
}

/// `0x004034F0`: the condition meant to spare Henry, Rudolf, Hunter and Jan is true for them as well.
#[test]
fn archers_and_jan_strike_at_close_range_like_everybody_else() {
    for edition in Edition::ALL {
        let expected = strikes(edition, BANDIT, 60, STATE_STANDING);
        assert!(expected > 0, "{edition:?}");
        for id in [HENRY_DAT, RUDOLF_DAT, HUNTER_DAT, JAN_DAT] {
            let struck = strikes(edition, id, 60, STATE_STANDING);
            assert_eq!(struck, expected, "{edition:?} {id}");
        }
    }
}

#[test]
fn nobody_strikes_out_of_reach_or_at_somebody_who_lies() {
    for id in [BANDIT, HENRY_DAT, RUDOLF_DAT, HUNTER_DAT, JAN_DAT] {
        assert_eq!(strikes(Edition::Vanilla, id, 80, STATE_STANDING), 0, "{id}");
        assert_eq!(strikes(Edition::Vanilla, id, 60, STATE_LYING), 0, "{id}");
    }
}

/// `0x00403A40`: one time in five that Jan considers a move of her own, she looks for somebody of her
/// team to heal, and does nothing else in that tick, whether she finds anybody or not.
#[test]
fn jan_lets_the_tick_pass_when_nobody_needs_healing() {
    const OTHER: usize = 2;
    // The other fighter's team, health and healable health, and whether Jan (team 2) heals.
    for (team, hp, dark_hp, heals) in [
        (2, 500, 500, false),
        (2, 300, 500, false),
        (2, 299, 500, true),
        (2, 199, 300, true),
        (2, 200, 300, false),
        (1, 100, 500, false),
    ] {
        let db = synthetic_db(Edition::Vanilla);
        let mut world = WorldState::new(Edition::Vanilla);
        world.set_background(&db.backgrounds[0], 0);
        assert!(world.spawn_fighter(&db, 0, JAN_DAT, 2, 400, 420, false));
        assert!(world.spawn_fighter(&db, 1, TARGET, 1, 700, 420, true));
        assert!(world.spawn_fighter(&db, 2, BANDIT, team, 500, 420, true));
        world.pool.slots[COMPUTER].mp = 500;
        world.pool.slots[OTHER].hp = hp;
        world.pool.slots[OTHER].dark_hp = dark_hp;
        let mut rng = Lf2Prng::new();
        let (mut looked, mut fired) = (0, 0);
        for _ in 0..TRIES {
            world.pool.slots[COMPUTER].click_duj = 0;
            world.pool.slots[COMPUTER].click_dua = 0;
            let mut ahead = rng.clone();
            ahead.next(0x3c, 1); // whether to consider one at all: always, on the hardest level
            let looks = ahead.next(0x71, 5) == 0;
            let done = ai_evaluate_character_special(
                &mut world.pool,
                &db,
                &mut rng,
                1,
                COMPUTER,
                STATE_STANDING as i32,
                STATE_STANDING as i32,
                0,
                300,
                1,
                2400,
                0,
                0,
            );
            let jan = &world.pool.slots[COMPUTER];
            let case = format!("team {team}, {hp} of {dark_hp}");
            assert_eq!(jan.click_duj == 3, looks && heals, "{case}");
            if looks {
                looked += 1;
                assert!(done, "{case}");
                assert_eq!(jan.click_dua, 0, "{case}");
                assert_eq!(rng.index_i(), ahead.index_i(), "{case}: rolled again");
            }
            fired += usize::from(jan.click_dua == 3);
        }
        assert!(looked > 0 && fired > 0, "looked {looked}, fired {fired}");
    }
}
