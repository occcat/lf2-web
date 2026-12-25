//! What pulls at weapons that were thrown. `0x0040E490` adds these to the falling speed every tick,
//! so a digit less puts the whole flight a little off.

use lf2_core::{Edition, MemoryVfs, TYPE_DRINK, TYPE_LIGHT_WEAPON, TYPE_THROW_WEAPON};
use lf2_data::{encrypt_dat, AssetDb};
use lf2_gameplay::{object_physics_tick, Object};

/// Id, type, state in the air and what a tick adds.
const WEAPONS: [(u32, u32, u32, f64); 8] = [
    (100, TYPE_LIGHT_WEAPON, 1002, 0.566_666_666_666_666_7),
    (101, TYPE_LIGHT_WEAPON, 1002, 1.133_333_333_333_333_3),
    (120, TYPE_LIGHT_WEAPON, 1002, 0.425),
    (124, TYPE_LIGHT_WEAPON, 1002, 0.169_999_999_999_999_98),
    (213, TYPE_LIGHT_WEAPON, 1002, 0.566_666_666_666_666_7),
    (102, TYPE_LIGHT_WEAPON, 1000, 1.7),
    (121, TYPE_THROW_WEAPON, 1002, 0.85),
    (122, TYPE_DRINK, 1002, 1.133_333_333_333_333_3),
];

#[test]
fn thrown_weapons_fall_as_fast_as_in_the_original() {
    let mut vfs = MemoryVfs::new();
    let mut list = String::from("<object>\n");
    for (id, kind, state, _) in WEAPONS {
        list += &format!("id: {id} type: {kind} file: data\\{id}.dat\n");
        let frame = format!("<frame> 40 throwing state: {state} wait: 1 next: 40 <frame_end>\n");
        vfs.write_file(&format!("data/{id}.dat"), encrypt_dat(frame.as_bytes()));
    }
    list += "<object_end>\n";
    vfs.write_file("data/data.txt", list.into_bytes());
    let db = AssetDb::load_from_vfs(Edition::Vanilla, &vfs, "data/data.txt", None).expect("db");

    for (id, _, _, gravity) in WEAPONS {
        let (index, file) = db.file_by_id(id).expect("known id");
        let mut weapon = Object::new();
        (weapon.file_idx, weapon.frame_id1) = (index, 40);
        (weapon.y, weapon.y_position) = (-100, -100.0);
        object_physics_tick(
            &mut weapon,
            file,
            db.traits(index),
            Edition::Vanilla,
            &mut Vec::new(),
            0,
        );
        assert_eq!(weapon.y_velocity, gravity, "{id}");
    }
}
