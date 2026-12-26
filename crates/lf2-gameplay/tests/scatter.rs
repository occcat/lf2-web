//! Attacks that break up into several: angels, Firzen's and Julian's balls, bats (`0x00406BA0`). All
//! of them start out in the very place of the one that breaks up, fractions of a pixel included.

use lf2_core::{Edition, Lf2Prng, MemoryVfs, ObjSlot};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{object_process_hit_fa, Object, ObjectPool};

/// Its frames have the `hit_Fa` of their number.
const SEED: u32 = 300;
const SEED_SLOT: usize = 20;
const FIGHTER: u32 = 1;
const PLACE: [f64; 3] = [600.75, -40.4, 412.3];

const JULIAN_BALL: u32 = 13;
const FIRZEN_BALLS: u32 = 9;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    let released = [219, 220, 221, 222, 225, 228];
    let objects: String = released
        .map(|id| format!("id: {id} type: 3 file: data\\ball.dat\n"))
        .concat();
    vfs.write_file(
        "data/data.txt",
        format!(
            "<object>\nid: {FIGHTER} type: 0 file: data\\fighter.dat\n\
             id: {SEED} type: 3 file: data\\seed.dat\n{objects}<object_end>\n"
        )
        .into_bytes(),
    );
    let mut write = |file: &str, frames: &str| {
        let text = format!("<bmp_begin>\nname: Any\n<bmp_end>\n{frames}");
        vfs.write_file(file, encrypt_dat(text.as_bytes()));
    };
    let plain = |frame: u32| format!("<frame> {frame} fly state: 3000 wait: 9 <frame_end>\n");
    write("data/fighter.dat", &plain(0));
    write("data/ball.dat", &plain(0));
    let seeds: String = [5, 6, 7, 8, 9, 13]
        .map(|kind| format!("<frame> {kind} fly state: 3000 wait: 9 hit_Fa: {kind} <frame_end>\n"))
        .concat();
    write("data/seed.dat", &(seeds + &plain(40)));
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// A seed with a friend and an enemy on the scene.
fn about_to_break_up(db: &AssetDb, hit_fa: u32) -> ObjectPool {
    let mut pool = ObjectPool::new();
    for (slot, id, team) in [(0, FIGHTER, 1), (1, FIGHTER, 2), (SEED_SLOT, SEED, 1)] {
        let object = &mut pool.slots[slot];
        object.file_idx = db.file_idx_by_id(id).expect("known id");
        object.team = team;
        [object.x_position, object.y_position, object.z_position] = PLACE;
        [object.x, object.y, object.z] = PLACE.map(|at| at as i32);
        pool.exists[slot] = true;
    }
    pool.slots[SEED_SLOT].frame_id1 = hit_fa;
    pool
}

#[test]
fn what_an_attack_breaks_up_into_starts_in_its_exact_place() {
    let db = synthetic_db();
    for hit_fa in [5, 6, 7, 8, FIRZEN_BALLS, JULIAN_BALL] {
        let mut pool = about_to_break_up(&db, hit_fa);
        object_process_hit_fa(
            &mut pool,
            &db,
            &mut Lf2Prng::new(),
            ObjSlot(SEED_SLOT as u16),
        );
        let place = |o: &Object| [o.x_position, o.y_position, o.z_position];
        let places: Vec<_> = (50..pool.exists.len())
            .filter(|&slot| pool.exists[slot])
            .map(|slot| place(&pool.slots[slot]))
            .collect();
        assert!(!places.is_empty(), "{hit_fa}");
        assert!(places.iter().all(|&at| at == PLACE), "{hit_fa} {places:?}");
    }
}

/// The number that chooses one of Firzen's two balls is drawn once there is room for it.
#[test]
fn a_full_scene_takes_no_random_number_for_a_ball_that_cannot_appear() {
    let db = synthetic_db();
    let draws = |full: bool| {
        let mut pool = about_to_break_up(&db, FIRZEN_BALLS);
        if full {
            pool.exists[50..].fill(true);
        }
        let mut rng = Lf2Prng::new();
        let before = (rng.index_i(), rng.index_j());
        object_process_hit_fa(&mut pool, &db, &mut rng, ObjSlot(SEED_SLOT as u16));
        assert!(!pool.exists[SEED_SLOT], "gone in any case");
        (rng.index_i(), rng.index_j()) != before
    };
    assert!(draws(false));
    assert!(!draws(true));
}
