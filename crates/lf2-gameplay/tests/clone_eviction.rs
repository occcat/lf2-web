//! With all 380 dynamic slots taken, clones make room for the enemy a stage waits for.

use lf2_core::{Edition, Lf2Prng, MemoryVfs, MAX_OBJECTS};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{
    ObjectPool, StageActiveQueueSlot, StageRuntime, StageSpawnEnv, StageUnitSpawnState,
};

const CLONER: u32 = 38;
const RECRUIT: u32 = 30;
const ENEMY: u32 = 31;
const STANDING: u32 = 0;
const HELPER: u32 = 5;
const HOLDING: u32 = 120;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        br#"
<object>
id: 38 type: 0 file: data\fighter.dat
id: 30 type: 0 file: data\fighter.dat
id: 31 type: 0 file: data\fighter.dat
<object_end>
"#
        .to_vec(),
    );
    let body = "centerx: 40 centery: 79 bdy: kind: 0 x: 20 y: 18 w: 43 h: 62 bdy_end:";
    vfs.write_file(
        "data/fighter.dat",
        encrypt_dat(
            format!(
                "<bmp_begin>\nname: Fighter\n<bmp_end>\n\
                 <frame> 0 standing pic: 0 state: 0 wait: 3 next: 999 {body} <frame_end>\n\
                 <frame> 5 helper pic: 999 state: 15 wait: 3 next: 1000 {body} <frame_end>\n\
                 <frame> 120 holding pic: 0 state: 9 wait: 3 next: 120 {body} \
                 cpoint: kind: 1 x: 40 y: 40 vaction: 130 cpoint_end: <frame_end>\n"
            )
            .as_bytes(),
        ),
    );
    AssetDb::load_from_vfs(Edition::Kate1, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// Fills every dynamic slot with recruits who have 180 HP.
fn full_pool(db: &AssetDb) -> ObjectPool {
    let mut pool = ObjectPool::new();
    for slot in 20..MAX_OBJECTS {
        let object = &mut pool.slots[slot];
        object.file_idx = db.file_idx_by_id(RECRUIT).expect("known id");
        (object.team, object.owner) = (1, slot as i32);
        (object.hp, object.max_hp) = (180, 180);
        pool.exists[slot] = true;
    }
    pool
}

fn put_clone(pool: &mut ObjectPool, db: &AssetDb, slot: usize, max_hp: i32, frame: u32) {
    let clone = &mut pool.slots[slot];
    clone.file_idx = db.file_idx_by_id(CLONER).expect("known id");
    (clone.clone, clone.owner, clone.frame_id1) = (0, 0, frame);
    (clone.hp, clone.max_hp) = (max_hp, max_hp);
}

/// The slot in which the enemy the stage waits for appears, or `-1`.
fn spawn_enemy(pool: &mut ObjectPool, db: &AssetDb) -> i32 {
    let mut stage = StageRuntime::new();
    stage.active_queue.push(StageActiveQueueSlot {
        unit_state: StageUnitSpawnState {
            id: ENEMY as i32,
            hp: 100,
            act: STANDING as i32,
            ..Default::default()
        },
        remaining_times: 0,
        active_obj_slot: -1,
        cooldown: 0,
        is_boss: false,
        is_soldier: false,
        is_ambient_loop: false,
    });
    let env = StageSpawnEnv::default();
    stage.spawn_queued_unit(pool, db, &mut Lf2Prng::new(), 0, 0, env)
}

#[test]
fn the_weakest_clone_goes_before_any_recruit() {
    let db = synthetic_db();
    let mut pool = full_pool(&db);
    put_clone(&mut pool, &db, 200, 500, STANDING);
    put_clone(&mut pool, &db, 300, 250, STANDING);
    put_clone(&mut pool, &db, 301, 250, STANDING);
    assert_eq!(spawn_enemy(&mut pool, &db), 300);
    assert_eq!(spawn_enemy(&mut pool, &db), 301);
    assert_eq!(spawn_enemy(&mut pool, &db), 200);
    assert_eq!(spawn_enemy(&mut pool, &db), 20, "then the recruits");
}

#[test]
fn clones_stay_while_a_slot_is_free() {
    let db = synthetic_db();
    let mut pool = full_pool(&db);
    put_clone(&mut pool, &db, 200, 10, STANDING);
    pool.exists[390] = false;
    assert_eq!(spawn_enemy(&mut pool, &db), 390);
    assert!(pool.exists[200]);
}

#[test]
fn clones_in_the_middle_of_a_move_stay() {
    let db = synthetic_db();
    let mut pool = full_pool(&db);
    put_clone(&mut pool, &db, 200, 10, HELPER);
    put_clone(&mut pool, &db, 201, 10, HOLDING);
    assert_eq!(spawn_enemy(&mut pool, &db), 20);
}
