//! Where the two of them stand on the tick of the catch. `0x0042E100` takes the `centerx` of the
//! caught frame from the file of whoever catches, and everything else about it from the victim's.

use lf2_core::{Edition, Lf2Prng, MemoryVfs, ObjSlot, VisualRng, FACING_LEFT, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{attack_process, cpoint_sync_single, does_attack_success, ObjectPool};

const CATCHER: u32 = 1;
const VICTIM: u32 = 2;
/// Catches the dizzy, by walking into them.
const WALKING: u32 = 5;
/// Catches anybody.
const LUNGE: u32 = 102;
const CATCHING: u32 = 120;
const CAUGHT: u32 = 130;
const DIZZY: u32 = 226;

fn synthetic_db() -> AssetDb {
    let catch = |kind: u32| {
        format!(
            "itr: kind: {kind} x: 0 y: 0 w: 120 h: 80 vrest: 1 \
             catchingact: {CATCHING} {CATCHING} caughtact: {CAUGHT} {CAUGHT} itr_end:"
        )
    };
    let fighter = |caught: &str| {
        let (walking, lunge) = (catch(1), catch(3));
        format!(
            "<bmp_begin>\nname: Fighter\n<bmp_end>\n\
             <frame> {WALKING} walk state: 1 centerx: 40 centery: 80 {walking} <frame_end>\n\
             <frame> {LUNGE} lunge state: 2 centerx: 40 centery: 80 {lunge} <frame_end>\n\
             <frame> {CATCHING} catch state: 9 centerx: 20 centery: 70 \
             cpoint: kind: 1 x: 50 y: 40 vaction: {CAUGHT} cpoint_end: <frame_end>\n\
             <frame> {CAUGHT} caught state: 10 {caught} cpoint_end: <frame_end>\n\
             <frame> {DIZZY} dizzy state: 16 centerx: 40 centery: 80 \
             bdy: kind: 0 x: 0 y: 0 w: 80 h: 80 bdy_end: <frame_end>\n"
        )
    };
    let mut vfs = MemoryVfs::new();
    let mut write = |file: &str, text: &str| vfs.write_file(file, encrypt_dat(text.as_bytes()));
    write(
        "data/catcher.dat",
        &fighter("centerx: 10 centery: 95 cpoint: kind: 2 x: 77 y: 40"),
    );
    write(
        "data/victim.dat",
        &fighter("centerx: 44 centery: 60 cpoint: kind: 2 x: 30 y: 40"),
    );
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\catcher.dat\n\
          id: 2 type: 0 file: data\\victim.dat\n<object_end>\n"
            .to_vec(),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// Both of them after a catch by `frame` at 300, with the victim at `x`.
fn caught(frame: u32, facing: u8, x: i32) -> ObjectPool {
    let db = synthetic_db();
    let mut pool = ObjectPool::new();
    for (slot, id, frame, x) in [(0, CATCHER, frame, 300), (1, VICTIM, DIZZY, x)] {
        let object = &mut pool.slots[slot];
        object.file_idx = db.file_idx_by_id(id).expect("known id");
        object.team = slot as u32 + 1;
        (object.x, object.x_position) = (x, f64::from(x));
        object.z = 400;
        (object.frame_id1, object.frame_id4) = (frame, frame);
        object.facing = facing;
        object.vulnerable_distance = 1000;
        pool.exists[slot] = true;
    }
    pool.slots[0].click_right = facing == FACING_RIGHT;
    pool.slots[0].click_left = facing == FACING_LEFT;
    let (mut rng, mut visual, mut audio) = (Lf2Prng::new(), VisualRng::new(7), Vec::new());
    does_attack_success(&mut pool, &db, &mut rng, ObjSlot(0), ObjSlot(1), 0);
    attack_process(
        &mut pool,
        &db,
        &mut rng,
        &mut visual,
        &mut audio,
        ObjSlot(0),
        0,
    );
    let [catcher, victim] = [&pool.slots[0], &pool.slots[1]];
    assert_eq!((catcher.frame_id1, victim.frame_id1), (CATCHING, CAUGHT));
    assert_eq!((catcher.cpoint_catcher, victim.cpoint_caught), (1, 0));
    pool
}

#[test]
fn a_catch_reads_the_centre_of_the_caught_frame_from_the_catcher() {
    for frame in [WALKING, LUNGE] {
        // 300 - 20 - 10 + 30 + 50 is 350, and the two of them share the way there from 340.
        let pool = caught(frame, FACING_RIGHT, 340);
        assert_eq!((pool.slots[0].x, pool.slots[1].x), (295, 345), "{frame}");
        // The height is that of the victim's own frame.
        assert_eq!(pool.slots[1].y_position, -10.0, "{frame}");

        let pool = caught(frame, FACING_LEFT, 260);
        assert_eq!((pool.slots[0].x, pool.slots[1].x), (305, 255), "{frame}");
    }
}

/// `0x004187B0` moves the victim along and says nothing about their speed.
#[test]
fn holding_someone_does_not_take_their_speed() {
    let db = synthetic_db();
    let mut pool = caught(LUNGE, FACING_RIGHT, 340);
    let victim = &mut pool.slots[1];
    (victim.x_velocity, victim.y_velocity, victim.z_velocity) = (3.0, 5.1, -1.5);
    let mut places = [0; 2];
    for x in &mut places {
        pool.slots[0].x += 40;
        cpoint_sync_single(&mut pool, &db, ObjSlot(0));
        *x = pool.slots[1].x;
    }
    assert_eq!(places[0] + 40, places[1], "carried along");
    let victim = &pool.slots[1];
    let speed = (victim.x_velocity, victim.y_velocity, victim.z_velocity);
    assert_eq!(speed, (3.0, 5.1, -1.5));
}
