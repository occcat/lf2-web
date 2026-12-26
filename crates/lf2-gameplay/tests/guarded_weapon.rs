//! A heavy weapon thrown at someone on guard goes on at two fifths of its speed (`0x0042E100`).
//! It is slowed only while it flies at them: one that has already passed them keeps its speed.

use lf2_core::{Edition, GameMode, MemoryVfs, FACING_LEFT, FACING_RIGHT};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{FrameInput, WorldState};

const STONE: u32 = 150;
const DEFEND: u32 = 110;
const GUARD_X: i32 = 600;

fn synthetic_db() -> AssetDb {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(
        "data/data.txt",
        b"<object>\nid: 1 type: 0 file: data\\fighter.dat\n\
          id: 150 type: 2 file: data\\stone.dat\n<object_end>\n\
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
              <frame> 110 defend pic: 0 state: 7 wait: 12 next: 999 centerx: 40 centery: 79 \
              bdy: kind: 0 x: 10 y: 10 w: 60 h: 65 bdy_end: <frame_end>\n",
        ),
    );
    vfs.write_file(
        "data/stone.dat",
        encrypt_dat(
            b"<bmp_begin>\nname: Stone\nweapon_hp: 800\n<bmp_end>\n\
              <frame> 0 air pic: 0 state: 2000 wait: 30 next: 0 centerx: 30 centery: 40 \
              itr: kind: 0 x: 0 y: 0 w: 60 h: 40 dvx: 10 fall: 70 vrest: 10 bdefend: 16 \
              injury: 50 itr_end: <frame_end>\n",
        ),
    );
    AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("synthetic db")
}

/// How fast a stone `offset` pixels from a guard, thrown at (`vx`, 5), flies after it hit them.
fn after_hit(db: &AssetDb, offset: i32, vx: f64) -> (f64, f64) {
    let mut world = WorldState::new(Edition::Vanilla);
    world.mode = GameMode::Vs;
    world.set_background(&db.backgrounds[0], 0);
    let x = GUARD_X + offset;
    assert!(world.spawn_fighter(db, 0, 1, 1, GUARD_X, 400, true));
    assert!(world.spawn_fighter(db, 1, STONE, 2, x, 400, true));
    let guard = &mut world.pool.slots[0];
    guard.frame_id1 = DEFEND;
    // A blow from behind is not blocked.
    guard.facing = if vx > 0.0 { FACING_LEFT } else { FACING_RIGHT };
    let stone = &mut world.pool.slots[1];
    (stone.y, stone.y_position) = (-30, -30.0);
    (stone.x_velocity, stone.z_velocity) = (vx, 5.0);
    stone.facing = if vx > 0.0 { FACING_RIGHT } else { FACING_LEFT };
    world.step_frame(db, &FrameInput::default());
    let (guard, stone) = (&world.pool.slots[0], &world.pool.slots[1]);
    assert_eq!(500 - guard.hp, 5, "blocked, a tenth gets through");
    (stone.x_velocity, stone.z_velocity)
}

#[test]
fn a_guard_slows_a_heavy_weapon_that_flies_at_them() {
    let db = synthetic_db();
    assert_eq!(after_hit(&db, -20, 10.0), (4.0, 2.0), "from the left");
    assert_eq!(after_hit(&db, 20, -10.0), (-4.0, 2.0), "from the right");
}

#[test]
fn a_heavy_weapon_that_has_passed_the_guard_keeps_its_speed() {
    let db = synthetic_db();
    assert_eq!(after_hit(&db, 20, 10.0), (10.0, 5.0), "to the right");
    assert_eq!(after_hit(&db, -20, -10.0), (-10.0, 5.0), "to the left");
    assert_eq!(after_hit(&db, 0, 10.0), (10.0, 5.0), "right above them");
}
