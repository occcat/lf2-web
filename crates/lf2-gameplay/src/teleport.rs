//! Teleport mechanics (`0x00403270`): closest enemy (`TELEPORT_TO_ENEMY = 1`) or
//! farthest ally (`TELEPORT_TO_TEAM = 2`).

use crate::object::ObjectPool;
use lf2_core::{
    ObjSlot, FACING_RIGHT, MAX_OBJECTS, TELEPORT_TO_ENEMY, TELEPORT_TO_TEAM, TYPE_CHARACTER,
};
use lf2_data::AssetDb;

/// 1:1 Lift of `0x00403270` (`global_t::teleport`).
pub fn teleport_entity(
    pool: &mut ObjectPool,
    db: &AssetDb,
    teleported_slot: ObjSlot,
    teleport_to: u32,
) {
    let tid = teleported_slot.as_usize();
    if tid >= MAX_OBJECTS || !pool.exists[tid] {
        return;
    }

    let (self_team, self_x, self_z, self_facing) = {
        let t = &pool.slots[tid];
        (t.team, t.x, t.z, t.facing)
    };

    let target_pos: Option<(i32, i32)> = if teleport_to == TELEPORT_TO_ENEMY {
        let mut min_distance = 10_000i32;
        let mut best: Option<(i32, i32)> = None;
        for i in 0..MAX_OBJECTS {
            if i == tid || !pool.exists[i] {
                continue;
            }
            let cand = &pool.slots[i];
            let Some(file) = db.file(cand.file_idx) else {
                continue;
            };
            if file.obj_type == TYPE_CHARACTER && cand.team != self_team && cand.hp > 0 {
                let dist = (cand.z - self_z).abs() + (cand.x - self_x).abs();
                if dist < min_distance {
                    min_distance = dist;
                    best = Some((cand.x, cand.z));
                }
            }
        }
        best
    } else if teleport_to == TELEPORT_TO_TEAM {
        let mut max_distance = -1i32;
        let mut best: Option<(i32, i32)> = None;
        for i in 0..MAX_OBJECTS {
            if i == tid || !pool.exists[i] {
                continue;
            }
            let cand = &pool.slots[i];
            let Some(file) = db.file(cand.file_idx) else {
                continue;
            };
            if file.obj_type == TYPE_CHARACTER && cand.team == self_team && cand.hp > 0 {
                let dist = (cand.z - self_z).abs() + (cand.x - self_x).abs();
                if dist > max_distance {
                    max_distance = dist;
                    best = Some((cand.x, cand.z));
                }
            }
        }
        best
    } else {
        return;
    };

    let obj = &mut pool.slots[tid];
    let Some((tx, tz)) = target_pos else {
        obj.y = 0;
        obj.y_position = 0.0;
        obj.x_velocity = 0.0;
        obj.y_velocity = 0.0;
        obj.z_velocity = 0.0;
        return;
    };

    let offset = if teleport_to == TELEPORT_TO_ENEMY {
        120
    } else {
        60
    };
    obj.y = 0;
    obj.z = tz + 1;
    obj.x = if self_facing == FACING_RIGHT {
        tx - offset
    } else {
        tx + offset
    };
    obj.x_position = f64::from(obj.x);
    obj.y_position = f64::from(obj.y);
    obj.z_position = f64::from(obj.z);
    obj.x_velocity = 0.0;
    obj.y_velocity = 0.0;
    obj.z_velocity = 0.0;
}
