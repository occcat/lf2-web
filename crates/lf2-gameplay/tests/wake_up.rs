//! Who cannot be hit for a while after getting up (`0x0040D960`). In easy games enemies can. The
//! expected values are those of the original's own battle loop, run once for each case.

use lf2_core::{Edition, GameMode, MemoryVfs};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const LYING: u32 = 230;
const CROUCHING: u32 = 219;
const DAVIS: u32 = 11;
const BANDIT: u32 = 30;
const BAT: u32 = 38;
const EASY: i32 = 2;
/// Difficulties as the original numbers them, from Crazy to Easy.
const DIFFICULTIES: [i32; 4] = [-1, 0, 1, EASY];
const PLAYER_TEAM: u32 = 1;
const ENEMY_TEAM: u32 = 5;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 11 type: 0 file: data\\fighter.dat\n\
          id: 30 type: 0 file: data\\fighter.dat\n\
          id: 38 type: 0 file: data\\fighter.dat\n<object_end>\n\
          <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n"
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
              <frame> 0 stand pic: 0 state: 0 wait: 3 next: 0 centerx: 40 centery: 79 <frame_end>\n\
              <frame> 219 crouch pic: 0 state: 15 wait: 90 next: 999 centerx: 40 centery: 79 \
              <frame_end>\n\
              <frame> 230 lying pic: 0 state: 14 wait: 1 next: 219 centerx: 40 centery: 79 \
              <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// How long someone cannot be hit, on the tick they get up.
fn safe_for(db: &AssetDb, mode: GameMode, difficulty: i32, id: u32, team: u32) -> i32 {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = mode;
    world.difficulty = difficulty;
    world.set_background(&db.backgrounds[0], 0);
    assert!(world.spawn_fighter(db, 0, id, team, 600, 400, true));
    let fighter = &mut world.pool.slots[0];
    (fighter.frame_id1, fighter.frame_id2) = (LYING, LYING);
    for _ in 0..10 {
        world.step_frame(db, &FrameInput::default());
        if world.pool.slots[0].frame_id1 == CROUCHING {
            return world.pool.slots[0].blink_time;
        }
    }
    panic!("still lying");
}

#[test]
fn enemies_can_be_hit_as_they_get_up_in_easy_games() {
    let db = synthetic_db();
    for mode in [GameMode::Vs, GameMode::Stage] {
        for id in [DAVIS, BAT] {
            let safe = DIFFICULTIES.map(|level| safe_for(&db, mode, level, id, ENEMY_TEAM));
            assert_eq!(safe, [15, 15, 15, 0], "{mode:?} {id}");
        }
    }
}

#[test]
fn soldiers_of_a_stage_can_be_hit_in_every_difficulty() {
    let db = synthetic_db();
    let safe = |mode| DIFFICULTIES.map(|level| safe_for(&db, mode, level, BANDIT, ENEMY_TEAM));
    assert_eq!(safe(GameMode::Stage), [0; 4]);
    assert_eq!(safe(GameMode::Vs), [15, 15, 15, 0]);
}

#[test]
fn players_are_safe_as_they_get_up_in_every_difficulty() {
    let db = synthetic_db();
    for mode in [GameMode::Vs, GameMode::Stage] {
        for id in [DAVIS, BANDIT, BAT] {
            let safe = DIFFICULTIES.map(|level| safe_for(&db, mode, level, id, PLAYER_TEAM));
            assert_eq!(safe, [15; 4], "{mode:?} {id}");
        }
    }
}
