//! Which of the objects within reach a held weapon hits. `0x00417400` settles that before anything
//! asks whether the weapon is swung at all, and draws a number when two are at the same distance.

use lf2_core::{Edition, Lf2Prng, MemoryVfs, ObjSlot, VisualRng, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{attack_process, does_attack_success, ObjectPool};

const FIGHTER: u32 = 1;
const STICK: u32 = 100;
const CARRYING: u32 = 5;
const SWINGING: u32 = 20;

const HOLDER_SLOT: usize = 0;
const NEAR_SLOTS: [usize; 2] = [1, 2];
const STICK_SLOT: usize = 50;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 100 type: 1 file: data\\stick.dat\n<object_end>\n"
            .to_vec(),
    );
    let hold = |frame: u32, attacking: u32| {
        format!(
            "<frame> {frame} hold state: 3 centerx: 40 centery: 80 \
             wpoint: kind: 1 x: 50 y: 40 weaponact: 20 attacking: {attacking} wpoint_end: \
             bdy: kind: 0 x: 0 y: 0 w: 80 h: 80 bdy_end: <frame_end>\n"
        )
    };
    let fighter = format!(
        "<bmp_begin>\nname: Fighter\n<bmp_end>\n{}{}",
        hold(CARRYING, 0),
        hold(SWINGING, 1)
    );
    vfs.write_file("data/fighter.dat", encrypt_dat(fighter.as_bytes()));
    vfs.write_file(
        "data/stick.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Stick\nweapon_hp: 200\n<bmp_end>\n\
              <weapon_strength_list>\n\
              entry: 1 normal\n dvx: 2 fall: 40 arest: 15 bdefend: 16 injury: 40\n\
              <weapon_strength_list_end>\n\
              <frame> 20 held state: 1001 centerx: 40 centery: 40 \
              itr: kind: 5 x: 0 y: 0 w: 80 h: 40 itr_end: <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// How much two opponents, just as far from the holder, lose to the stick, and whether that took a
/// random number.
fn within_reach(holding: u32) -> (i32, bool) {
    let db = synthetic_db();
    let mut pool = ObjectPool::new();
    let mut put = |slot: usize, id: u32, team: u32, x: i32, frame: u32| {
        let object = &mut pool.slots[slot];
        object.file_idx = db.file_idx_by_id(id).expect("known id");
        object.team = team;
        (object.x, object.x_position) = (x, f64::from(x));
        object.z = 400;
        (object.frame_id1, object.frame_id4) = (frame, frame);
        object.facing = FACING_RIGHT;
        pool.exists[slot] = true;
    };
    put(HOLDER_SLOT, FIGHTER, 1, 300, holding);
    put(NEAR_SLOTS[0], FIGHTER, 2, 270, CARRYING);
    put(NEAR_SLOTS[1], FIGHTER, 2, 330, CARRYING);
    put(STICK_SLOT, STICK, 1, 300, 20);
    let holder = &mut pool.slots[HOLDER_SLOT];
    (holder.weapon_type, holder.weapon_id) = (1, STICK_SLOT as i32);
    let stick = &mut pool.slots[STICK_SLOT];
    (stick.weapon_type, stick.holder_id) = (-1, HOLDER_SLOT as i32);

    let (mut rng, mut visual, mut audio) = (Lf2Prng::new(), VisualRng::new(7), Vec::new());
    let before = (rng.index_i(), rng.index_j());
    let stick = ObjSlot(STICK_SLOT as u16);
    for near in NEAR_SLOTS {
        does_attack_success(&mut pool, &db, &mut rng, stick, ObjSlot(near as u16), 0);
    }
    let drew = (rng.index_i(), rng.index_j()) != before;
    attack_process(&mut pool, &db, &mut rng, &mut visual, &mut audio, stick, 0);
    let lost = NEAR_SLOTS.map(|near| 500 - pool.slots[near].hp);
    (lost.iter().sum(), drew)
}

#[test]
fn a_swung_weapon_hits_one_of_two_at_the_same_distance() {
    assert_eq!(within_reach(SWINGING), (40, true));
}

/// Leaving the number out shifts every random number of the rest of the match.
#[test]
fn a_carried_weapon_hits_nobody_and_draws_all_the_same() {
    assert_eq!(within_reach(CARRYING), (0, true));
}
