//! Core entity lifecycle (`0x004061d0`), `opoint`/`hit_Fa` (`0x00406a20` / `0x00406ba0`),
//! 9 special-move combos (`0x00412800..0x00412f40`), frame advancement (`0x0040d960`),
//! per-type physics (`0x0040e490`), input/state machine (`0x00413080`), broadphase collision step
//! (`0x00419380`), velocity averaging (`0x004196f0`), and network input unpacking (`0x004197a0`).

use crate::attack::does_attack_success;
use crate::broadphase::sweep_broadphase_pairs;
use crate::events::{AudioEvent, InputState, NoopObserver, SimObserver};
use crate::grapple::world_process_firzen_fusion;
use crate::object::{Object, ObjectPool, OccupiedSlots, NEWBORN_SPEED};
use lf2_core::{
    Edition, FileIdx, Lf2Prng, ObjSlot, BAT_CHASE_DAT, BROKEN_WEAPON_DAT, FACING_LEFT,
    FACING_RIGHT, FIREN_FLAME_DAT, FIRZEN_CHASEF_DAT, FREEZE_COLUMN_DAT, JAN_CHASEH_DAT,
    JAN_CHASE_DAT, JULIAN_BALL_DAT, MAX_FRAMES, MAX_OBJECTS, STATE_BURNING, STATE_DASHING,
    STATE_FALLING, STATE_FIRE_RUN, STATE_ICE, STATE_JUMPING, STATE_LYING, STATE_ROWING,
    STATE_RUNNING, STATE_STANDING, STATE_WALKING, TYPE_ATTACK, TYPE_CHARACTER, TYPE_DRINK,
    TYPE_HEAVY_WEAPON, TYPE_LIGHT_WEAPON, TYPE_THROW_WEAPON,
};
use lf2_data::{AssetDb, FileDef, FileTraits, FrameDef};

const HEAVY_WEAPON_TYPE: i32 = TYPE_HEAVY_WEAPON as i32;

/// 1:1 Lift of `0x00406a20` (`object_spawn_opoint`): spawns an object in free slot `50..400`.
///
/// Every caller passes a frame hard-coded for the vanilla file, so a file that does not define it
/// spawns nothing. Neither does `None`, for an object that the edition of the caller does not have.
#[allow(clippy::too_many_arguments)]
pub fn object_spawn_opoint(
    pool: &mut ObjectPool,
    db: &AssetDb,
    file_idx: Option<FileIdx>,
    owner: i32,
    frame_id: u32,
    team: u32,
    x: i32,
    y: i32,
    z: i32,
    vx: f64,
    vy: f64,
    vz: f64,
    facing: u8,
) -> Option<ObjSlot> {
    let slot = pool.find_free_slot(50)?;
    let fidx = file_idx?;
    let file = db.file(fidx)?;
    if !file.frames.is_present(frame_id as i32) {
        return None;
    }

    let obj = &mut pool.slots[slot.as_usize()];
    obj.reset_newborn();
    obj.file_idx = fidx;
    obj.weapon_hp = file.weapon_hp;
    obj.owner = owner;
    obj.x = x;
    obj.y = y;
    obj.z = z;
    obj.team = team;
    obj.x_position = f64::from(x);
    obj.y_position = f64::from(y);
    obj.z_position = f64::from(z);
    obj.frame_id1 = frame_id;
    obj.x_velocity = vx;
    obj.y_velocity = vy;
    obj.z_velocity = vz;
    obj.facing = facing;
    pool.exists[slot.as_usize()] = true;
    Some(slot)
}

/// 1:1 Lift of `0x00406ba0` (`object_process_hit_fa`, opcodes `1..=14`) including
/// `a7a3cc7` `mirror_vanilla_bat_launch` for Vanilla `BAT_CHASE_DAT` left-facing symmetry.
pub fn object_process_hit_fa(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    obj_slot: ObjSlot,
) {
    let oid = obj_slot.as_usize();
    if oid >= MAX_OBJECTS || !pool.exists[oid] {
        return;
    }
    let fidx = pool.slots[oid].file_idx;
    let Some(file) = db.file(fidx) else {
        return;
    };
    let fid1 = pool.slots[oid].frame_id1 as usize;
    let Some(cur_frame) = file.frames.get(fid1) else {
        return;
    };
    let hit_fa = cur_frame.hit_fa as i32;
    // The numbers below are those of the edition that the object comes from.
    let refer = |id| db.resolve_ref(fidx, id);
    let (owner, team, ox, oy, oz, ovx, ovy, ovz, place, facing) = {
        let o = &pool.slots[oid];
        (
            o.owner,
            o.team,
            o.x,
            o.y,
            o.z,
            o.x_velocity,
            o.y_velocity,
            o.z_velocity,
            o.exact_place(),
            o.facing,
        )
    };

    if hit_fa == 11 {
        object_spawn_opoint(
            pool,
            db,
            refer(FIREN_FLAME_DAT),
            owner,
            109,
            team,
            ox,
            oy,
            oz,
            ovx,
            ovy,
            ovz,
            facing,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FIRZEN_CHASEF_DAT),
            owner,
            81,
            team,
            ox,
            oy - 100,
            oz,
            ovx,
            ovy,
            ovz,
            facing,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FREEZE_COLUMN_DAT),
            owner,
            100,
            team,
            ox + 80,
            oy - 3,
            oz,
            ovx,
            ovy,
            ovz - 7.0,
            FACING_RIGHT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FREEZE_COLUMN_DAT),
            owner,
            100,
            team,
            ox + 100,
            oy - 3,
            oz,
            ovx,
            ovy,
            ovz,
            FACING_RIGHT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FREEZE_COLUMN_DAT),
            owner,
            100,
            team,
            ox + 80,
            oy - 3,
            oz,
            ovx,
            ovy,
            ovz + 7.0,
            FACING_RIGHT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FREEZE_COLUMN_DAT),
            owner,
            100,
            team,
            ox - 80,
            oy - 3,
            oz,
            ovx,
            ovy,
            ovz - 7.0,
            FACING_LEFT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FREEZE_COLUMN_DAT),
            owner,
            100,
            team,
            ox - 100,
            oy - 3,
            oz,
            ovx,
            ovy,
            ovz,
            FACING_LEFT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FREEZE_COLUMN_DAT),
            owner,
            100,
            team,
            ox - 80,
            oy - 3,
            oz,
            ovx,
            ovy,
            ovz + 7.0,
            FACING_LEFT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FIREN_FLAME_DAT),
            owner,
            50,
            team,
            ox - 30,
            oy - 1,
            oz - 5,
            ovx,
            ovy,
            ovz,
            FACING_LEFT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FIREN_FLAME_DAT),
            owner,
            50,
            team,
            ox + 30,
            oy - 1,
            oz - 5,
            ovx,
            ovy,
            ovz,
            FACING_LEFT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FIREN_FLAME_DAT),
            owner,
            50,
            team,
            ox - 30,
            oy - 1,
            oz + 2,
            ovx,
            ovy,
            ovz,
            FACING_RIGHT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FIREN_FLAME_DAT),
            owner,
            50,
            team,
            ox + 30,
            oy - 1,
            oz + 2,
            ovx,
            ovy,
            ovz,
            FACING_RIGHT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FIREN_FLAME_DAT),
            owner,
            50,
            team,
            ox,
            oy - 1,
            oz - 9,
            ovx,
            ovy,
            ovz,
            FACING_LEFT,
        );
        object_spawn_opoint(
            pool,
            db,
            refer(FIREN_FLAME_DAT),
            owner,
            50,
            team,
            ox,
            oy - 1,
            oz + 6,
            ovx,
            ovy,
            ovz,
            FACING_RIGHT,
        );
        pool.exists[oid] = false;
        return;
    }

    if hit_fa == 8 {
        let mut candidates = [0i32; MAX_OBJECTS];
        let mut cand_count = 0usize;
        for i in 0..MAX_OBJECTS {
            if pool.exists[i] {
                let c = &pool.slots[i];
                if let Some(cf) = db.file(c.file_idx) {
                    if cf.obj_type == TYPE_CHARACTER && c.team != team && c.hp > 0 {
                        candidates[cand_count] = i as i32;
                        cand_count += 1;
                    }
                }
            }
        }
        let mut amount = if cand_count > 4 {
            (cand_count as i32 - 3) / 2 + 3
        } else {
            3
        };
        while amount > 0 {
            if let Some(s) = object_spawn_opoint(
                pool,
                db,
                refer(BAT_CHASE_DAT),
                owner,
                0,
                team,
                ox,
                oy,
                oz,
                0.0,
                0.0,
                0.0,
                facing,
            ) {
                let bat = &mut pool.slots[s.as_usize()];
                bat.set_exact_place(place);
                // mirror_vanilla_bat_launch (a7a3cc7): mirror initial X velocity on left-facing Vanilla bat launch
                let mut vx = f64::from(rng.next(4, 21) - 11);
                if db.home_edition(fidx) == Edition::Vanilla && facing == FACING_LEFT {
                    vx = -vx;
                }
                bat.x_velocity = vx;
                bat.y_velocity = 3.0 - f64::from(rng.next(5, 24)) * 0.25;
                bat.z_velocity = 3.0 - f64::from(rng.next(6, 24)) * 0.25;
                bat.chase_target = if cand_count == 0 {
                    oid as i32
                } else {
                    candidates[rng.next(7, cand_count as i32) as usize]
                };
            }
            amount -= 1;
        }
        pool.exists[oid] = false;
        return;
    }

    if hit_fa == 13 {
        let mut candidates = [0i32; MAX_OBJECTS];
        let mut cand_count = 0usize;
        for i in 0..MAX_OBJECTS {
            if pool.exists[i] {
                let c = &pool.slots[i];
                if let Some(cf) = db.file(c.file_idx) {
                    if cf.obj_type == TYPE_CHARACTER && c.team != team && c.hp > 0 {
                        candidates[cand_count] = i as i32;
                        cand_count += 1;
                    }
                }
            }
        }
        if let Some(s) = object_spawn_opoint(
            pool,
            db,
            refer(JULIAN_BALL_DAT),
            owner,
            0,
            team,
            ox,
            oy,
            oz,
            ovx,
            NEWBORN_SPEED, // The only one of these that the original does not set.
            0.0,
            facing,
        ) {
            let jb = &mut pool.slots[s.as_usize()];
            jb.y = rng.next(8, 7) - 3 + oy;
            jb.set_exact_place(place);
            jb.z_velocity = (3.0 - f64::from(rng.next(11, 24)) * 0.25) + ovz;
            jb.chase_target = if cand_count == 0 {
                oid as i32
            } else {
                candidates[rng.next(12, cand_count as i32) as usize]
            };
        }
        pool.exists[oid] = false;
        return;
    }

    if hit_fa == 5 {
        for i in 0..MAX_OBJECTS {
            if pool.exists[i] {
                let (ally_x, is_valid) = {
                    let a = &pool.slots[i];
                    let ok = db
                        .file(a.file_idx)
                        .map(|f| f.obj_type == TYPE_CHARACTER)
                        .unwrap_or(false)
                        && a.team == team
                        && a.hp > 0;
                    (a.x, ok)
                };
                if is_valid {
                    if let Some(s) = object_spawn_opoint(
                        pool,
                        db,
                        refer(JAN_CHASEH_DAT),
                        owner,
                        0,
                        team,
                        ox,
                        oy,
                        oz,
                        0.0,
                        0.0,
                        0.0,
                        FACING_RIGHT,
                    ) {
                        let angel = &mut pool.slots[s.as_usize()];
                        angel.set_exact_place(place);
                        angel.x_velocity = f64::from((ally_x - angel.x) / 50);
                        angel.y_velocity = 0.0;
                        angel.z_velocity = 0.0;
                        angel.facing = FACING_RIGHT;
                        angel.chase_target = i as i32;
                    }
                }
            }
        }
        pool.exists[oid] = false;
        return;
    }

    if hit_fa == 6 || hit_fa == 9 {
        let minimum = if hit_fa == 9 { 4 } else { 0 };
        let maximum = if hit_fa == 6 { 7 } else { 10 };
        let mut spawned = 0i32;
        let mut pass = 0i32;
        let mut last_ok = true;
        loop {
            for i in 0..MAX_OBJECTS {
                if !pool.exists[i] {
                    continue;
                }
                let (enemy_x, is_enemy) = {
                    let e = &pool.slots[i];
                    let ok = db
                        .file(e.file_idx)
                        .map(|f| f.obj_type == TYPE_CHARACTER)
                        .unwrap_or(false)
                        && e.team != team
                        && e.hp > 0
                        && (spawned < minimum || pass == 0);
                    (e.x, ok)
                };
                if is_enemy {
                    spawned += 1;
                    // Which ball comes out is drawn only once there is room for it.
                    if pool.find_free_slot(50).is_none() {
                        last_ok = false;
                        break;
                    }
                    let spawn_id = if hit_fa == 6 {
                        JAN_CHASE_DAT
                    } else {
                        FIRZEN_CHASEF_DAT + rng.next(13, 2) as u32
                    };
                    let Some(s) = object_spawn_opoint(
                        pool,
                        db,
                        refer(spawn_id),
                        owner,
                        0,
                        team,
                        ox,
                        oy,
                        oz,
                        0.0,
                        0.0,
                        0.0,
                        FACING_RIGHT,
                    ) else {
                        last_ok = false;
                        break;
                    };
                    let sp = &mut pool.slots[s.as_usize()];
                    sp.set_exact_place(place);
                    if hit_fa == 6 {
                        sp.x_velocity = f64::from((enemy_x - sp.x) / 50);
                        sp.y_velocity = f64::from(-4 - rng.next(14, 4));
                    } else {
                        sp.x_velocity = f64::from(rng.next(15, 21) - 11);
                        sp.y_velocity = -2.0 - f64::from(rng.next(16, 40)) / 6.0;
                    }
                    sp.z_velocity = 0.0;
                    sp.facing = FACING_RIGHT;
                    sp.chase_target = i as i32;
                    if spawned >= maximum {
                        break;
                    }
                }
            }
            pass += 1;
            if !(spawned < minimum && spawned != 0 && last_ok && spawned < maximum) {
                break;
            }
        }
        pool.exists[oid] = false;
        return;
    }

    if hit_fa == 7 {
        if let Some(s) = object_spawn_opoint(
            pool,
            db,
            Some(fidx),
            owner,
            40,
            team,
            ox,
            oy,
            oz,
            0.0,
            0.0,
            0.0,
            FACING_RIGHT,
        ) {
            pool.slots[s.as_usize()].set_exact_place(place);
        }
    } else if hit_fa == 10 {
        let obj = &mut pool.slots[oid];
        obj.x_velocity += if obj.x_velocity >= 0.0 { 1.1 } else { -1.1 };
        obj.x_velocity = obj.x_velocity.clamp(-30.0, 30.0);
        if obj.y_position > 3.0 {
            obj.y_position = 3.0;
        }
        obj.facing = if obj.x_velocity <= 0.0 {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };
        return;
    }

    // Unified U12 (@0x2F8) deflected team check via `Option<ObjSlot>` (None = never matches P1!)
    let deflected_team: Option<u32> = pool.slots[oid]
        .thrower_slot
        .and_then(|ts| pool.get(ts))
        .map(|o| o.team);

    if !matches!(hit_fa, 4..=7) {
        let tid = pool.slots[oid].chase_target;
        let valid_target = if tid >= 0 && (tid as usize) < MAX_OBJECTS && pool.exists[tid as usize]
        {
            let t = &pool.slots[tid as usize];
            db.file(t.file_idx)
                .and_then(|tf| tf.frames.get_or_blank(t.frame_id1 as usize))
                .map(|fr| {
                    t.hp > 0
                        && fr.state != STATE_LYING
                        && t.blink_time.abs() < 3
                        && t.team != team
                        && Some(t.team) != deflected_team
                })
                .unwrap_or(false)
        } else {
            false
        };

        if !valid_target {
            let mut best_dist = 10_000i32;
            let mut best_slot = pool.slots[oid].chase_target;
            for i in 0..MAX_OBJECTS {
                if i == oid || !pool.exists[i] {
                    continue;
                }
                let cand = &pool.slots[i];
                let Some(cf) = db.file(cand.file_idx) else {
                    continue;
                };
                if cf.obj_type == TYPE_CHARACTER
                    && cand.team != team
                    && Some(cand.team) != deflected_team
                {
                    let Some(cfr) = cf.frames.get_or_blank(cand.frame_id1 as usize) else {
                        continue;
                    };
                    if (cfr.state == STATE_LYING || cand.blink_time.abs() > 2) && best_slot != -1 {
                        continue;
                    }
                    if cand.hp > 0 {
                        let d = (cand.z - oz).abs() + (cand.x - ox).abs();
                        if d < best_dist {
                            best_dist = d;
                            best_slot = i as i32;
                        }
                    }
                }
            }
            pool.slots[oid].chase_target = best_slot;
            if best_slot == -1 {
                pool.slots[oid].hp = 0;
                return;
            }
        }
    }

    let target_id = pool.slots[oid].chase_target;
    if target_id < 0 || (target_id as usize) >= MAX_OBJECTS {
        return;
    }
    let tid = target_id as usize;
    let (tx, ty, tz, t_yp, t_hp, t_is_char) = {
        let t = &pool.slots[tid];
        let is_char = db
            .file(t.file_idx)
            .map(|f| f.obj_type == TYPE_CHARACTER)
            .unwrap_or(false);
        (t.x, t.y, t.z, t.y_position, t.hp, is_char)
    };

    if hit_fa == 1 {
        let obj = &mut pool.slots[oid];
        if obj.x < tx {
            obj.x_velocity += 0.85;
        }
        if tx < obj.x {
            obj.x_velocity -= 0.85;
        }
        if obj.z + 7 < tz {
            obj.z_velocity += 0.3;
        }
        if tz < obj.z - 7 {
            obj.z_velocity -= 0.3;
        }
        obj.y_velocity /= 1.4;
        if t_is_char {
            if obj.y_position + 10.0 < t_yp {
                obj.y_position += 1.2;
            }
            if t_yp < obj.y_position + 10.0 {
                obj.y_position -= 1.2;
            }
        } else if obj.y_position > 0.0 {
            obj.y_position += 1.0;
        }
        obj.x_velocity = obj.x_velocity.clamp(-13.0, 13.0);
        obj.z_velocity = obj.z_velocity.clamp(-2.0, 2.0);
        if obj.y_position > 1.0 {
            obj.y_position = 1.0;
        }
        obj.facing = if obj.x_velocity <= 0.0 {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };
        return;
    }

    if hit_fa == 4
        && t_hp > 0
        && tx - 30 < ox
        && ox < tx + 30
        && ty - 80 < oy
        && oy < ty
        && tz - 10 < oz
        && oz < tz + 10
    {
        let obj = &mut pool.slots[oid];
        obj.x_velocity = 0.0;
        obj.y_velocity = 0.0;
        obj.z_velocity = 0.0;
        obj.frame_id1 = 60;
        pool.slots[tid].heal_timer = 100;
        return;
    }

    let chasing = matches!(hit_fa, 2 | 4 | 7 | 12 | 14);
    let obj_alive = pool.exists[oid];
    let obj = &mut pool.slots[oid];

    if chasing && obj.hp > 0 && obj_alive {
        if obj.x < tx {
            obj.x_velocity += 0.7;
        }
        if tx < obj.x {
            obj.x_velocity -= 0.7;
        }
        if hit_fa == 7 {
            if obj.x < tx {
                obj.x_velocity += 0.7;
            }
            if tx < obj.x {
                obj.x_velocity -= 0.7;
            }
        }
        if obj.z + 5 < tz {
            obj.z_velocity += 0.4;
        }
        if tz < obj.z - 5 {
            obj.z_velocity -= 0.4;
        }

        if matches!(hit_fa, 2 | 4 | 12) {
            obj.y_velocity /= 1.4;
            if t_is_char {
                if obj.y_position + 40.0 < t_yp {
                    obj.y_position += 1.0;
                }
                if t_yp < obj.y_position + 40.0 {
                    obj.y_position -= 1.0;
                }
            } else if obj.y_position > 0.0 {
                obj.y_position += 1.0;
            }
        } else if hit_fa == 7 {
            if obj.y_velocity < 4.0 {
                obj.y_velocity += 0.4;
            }
            obj.y_position += obj.y_velocity;
            if obj.y > -25 {
                obj.frame_id1 = 60;
                obj.x_velocity = 0.0;
                obj.y_velocity = 0.0;
                obj.z_velocity = 0.0;
            }
        }

        obj.x_velocity = obj.x_velocity.clamp(-14.0, 14.0);
        if obj.y_position > 1.4 {
            obj.y_position = 1.4;
        }
        let max_z = if hit_fa == 14 { 1.5 } else { 2.2 };
        obj.z_velocity = obj.z_velocity.clamp(-max_z, max_z);
        obj.facing = if obj.x_velocity <= 0.0 {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };

        let speed = obj.x_velocity.abs();
        if hit_fa == 14 {
            if speed >= 8.0 {
                if obj.frame_id1 >= 41 {
                    obj.frame_id1 = obj.frame_id1.wrapping_sub(50);
                }
            } else if obj.frame_id1 < 10 {
                obj.frame_id1 += 50;
            }
            return;
        }
        if hit_fa == 2 {
            if speed > 14.0 {
                if obj.frame_id1 != 5 && obj.frame_id1 != 6 {
                    obj.frame_id1 = 5;
                }
            } else if speed > 7.0 {
                if obj.frame_id1 != 3 && obj.frame_id1 != 4 {
                    obj.frame_id1 = 3;
                }
            } else if obj.frame_id1 != 1 && obj.frame_id1 != 2 {
                obj.frame_id1 = 1;
            }
        }
        return;
    }

    if chasing && (obj.hp <= 0 || !obj_alive) {
        obj.x_velocity += if obj.x_velocity >= 0.0 { 2.0 } else { -2.0 };
        obj.x_velocity = obj.x_velocity.clamp(-17.0, 17.0);
        if matches!(hit_fa, 2 | 4 | 14 | 12) {
            if obj.y_position > 1.4 {
                obj.y_position = 1.4;
            }
        } else if hit_fa == 7 {
            if obj.y_velocity < 4.0 {
                obj.y_velocity += 0.4;
            }
            obj.y_position += obj.y_velocity;
            if obj.y > -25 {
                obj.frame_id1 = 60;
                obj.y = -25;
                obj.x_velocity = 0.0;
                obj.y_velocity = 0.0;
                obj.z_velocity = 0.0;
            }
        }
        obj.facing = if obj.x_velocity <= 0.0 {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };
        let speed = obj.x_velocity.abs();
        if hit_fa == 2 {
            if speed > 14.0 {
                if obj.frame_id1 != 5 && obj.frame_id1 != 6 {
                    obj.frame_id1 = 5;
                }
            } else if speed > 7.0 {
                if obj.frame_id1 != 3 && obj.frame_id1 != 4 {
                    obj.frame_id1 = 3;
                }
            } else if obj.frame_id1 != 1 && obj.frame_id1 != 2 {
                obj.frame_id1 = 1;
            }
        }
        return;
    }

    if hit_fa == 3 {
        if obj.x < tx {
            obj.x_velocity += 0.7;
        }
        if tx < obj.x {
            obj.x_velocity -= 0.7;
        }
        if obj.z + 10 < tz {
            obj.z_velocity += 0.17;
        }
        if tz < obj.z - 10 {
            obj.z_velocity -= 0.17;
        }
        obj.x_velocity = obj.x_velocity.clamp(-16.0, 16.0);
        obj.z_velocity = obj.z_velocity.clamp(-2.4, 2.4);
    }
}

/// 1:1 Lift of `0x0040e450`: 5-entry input history shift register.
#[inline]
pub fn object_input_history_push(obj: &mut Object, key_code: i32) {
    obj.input_history[0] = obj.input_history[1];
    obj.input_history[1] = obj.input_history[2];
    obj.input_history[2] = obj.input_history[3];
    obj.input_history[3] = obj.input_history[4];
    obj.input_history[4] = key_code;
}

/// 1:1 Lift of `0x0040e170`: Combo timer == 5 interruption check helper.
pub fn object_combo_interrupted(obj: &Object, expected_key: char, advanced: i32) -> bool {
    if advanced == 0 {
        return obj.attack_press == 5
            || obj.jump_press == 5
            || obj.defend_press == 5
            || obj.left_press == 5
            || obj.up_press == 5
            || obj.down_press == 5
            || obj.right_press == 5;
    }
    if advanced != 1 {
        return false;
    }
    match expected_key {
        'U' => {
            obj.attack_press == 5
                || obj.jump_press == 5
                || obj.defend_press == 5
                || obj.left_press == 5
                || obj.down_press == 5
                || obj.right_press == 5
        }
        'D' => {
            obj.attack_press == 5
                || obj.jump_press == 5
                || obj.defend_press == 5
                || obj.left_press == 5
                || obj.up_press == 5
                || obj.right_press == 5
        }
        'L' => {
            obj.attack_press == 5
                || obj.jump_press == 5
                || obj.defend_press == 5
                || obj.up_press == 5
                || obj.down_press == 5
                || obj.right_press == 5
        }
        'R' => {
            obj.attack_press == 5
                || obj.jump_press == 5
                || obj.defend_press == 5
                || obj.left_press == 5
                || obj.up_press == 5
                || obj.down_press == 5
        }
        'd' => {
            obj.attack_press == 5
                || obj.jump_press == 5
                || obj.left_press == 5
                || obj.up_press == 5
                || obj.down_press == 5
                || obj.right_press == 5
        }
        'j' => {
            obj.attack_press == 5
                || obj.defend_press == 5
                || obj.left_press == 5
                || obj.up_press == 5
                || obj.down_press == 5
                || obj.right_press == 5
        }
        'a' => {
            obj.jump_press == 5
                || obj.defend_press == 5
                || obj.left_press == 5
                || obj.up_press == 5
                || obj.down_press == 5
                || obj.right_press == 5
        }
        _ => false,
    }
}

/// 1:1 Lift of `0x0040e2d0`: Frame transition & HP/MP cost (`mp/1000*10` HP + `mp%1000` MP).
pub fn object_frame_transition(
    obj: &mut Object,
    file: &FileDef,
    target_frame: i32,
    match_running: bool,
) -> bool {
    object_frame_transition_observed(
        obj,
        ObjSlot(0),
        file,
        target_frame,
        match_running,
        &mut NoopObserver,
    )
}

/// Observed variant of `object_frame_transition` firing `SimObserver::on_frame_enter` (QA hook #1).
pub fn object_frame_transition_observed<O: SimObserver>(
    obj: &mut Object,
    slot: ObjSlot,
    file: &FileDef,
    mut target_frame: i32,
    match_running: bool,
    observer: &mut O,
) -> bool {
    let flip_facing = target_frame < 0;
    if flip_facing {
        target_frame = -target_frame;
    }
    if target_frame == 999 {
        target_frame = 0;
    }
    if target_frame < 0 || (target_frame as usize) >= MAX_FRAMES {
        return false;
    }
    let Some(target) = file.frames.get(target_frame as usize) else {
        return false;
    };

    if !match_running {
        obj.frame_id1 = target_frame as u32;
        obj.clear_press_timers();
        return true;
    }

    let hp_div = target.mp / 1000;
    let mp_rem = target.mp % 1000;
    if mp_rem <= obj.mp {
        let hp_cost = hp_div * 10;
        if hp_cost < obj.hp {
            obj.hp -= hp_cost;
            obj.mp -= mp_rem;
            obj.hp_lost = obj.hp_lost.wrapping_add(hp_cost as u32);
            obj.frame_id1 = target_frame as u32;
            observer.on_frame_enter(slot, obj.frame_id1);
            obj.mp_used = obj.mp_used.wrapping_add(mp_rem as u32);
            if flip_facing {
                obj.facing = 1 - obj.facing;
            }
            obj.clear_press_timers();
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn run_standard_combo<F, O: SimObserver>(
    obj: &mut Object,
    slot: ObjSlot,
    file: &FileDef,
    stage_getter: impl Fn(&Object) -> u8,
    stage_setter: impl Fn(&mut Object, u8),
    mid_press: i8,
    mid_key: char,
    final_press: i8,
    final_key: char,
    target_getter: F,
    override_facing: Option<u8>,
    match_running: bool,
    paired_combo_inputs: bool,
    observer: &mut O,
) where
    F: Fn(&FrameDef) -> u32,
{
    let mut stage = stage_getter(obj);
    let initial_stage = stage;
    let mut advanced = 0i32;

    // ntsd_paired_combo_inputs: only ignore presses consumed by this combo when Guard+Dir
    // or Dir+Finisher land on the same browser update tick.
    let interrupted = |obj: &Object, cur_stage: u8, expected: char, adv: i32| -> bool {
        if cur_stage < initial_stage + 2
            || !paired_combo_inputs
            || (cur_stage == 3 && obj.frame_id1 != 110 && obj.frame_id1 != 111)
        {
            return object_combo_interrupted(obj, expected, adv);
        }
        (obj.defend_press == 5 && initial_stage != 0)
            || (obj.up_press == 5 && mid_key != 'U')
            || (obj.down_press == 5 && mid_key != 'D')
            || (obj.left_press == 5 && mid_key != 'L')
            || (obj.right_press == 5 && mid_key != 'R')
            || (obj.jump_press == 5 && (cur_stage != 3 || final_key != 'j'))
            || (obj.attack_press == 5 && (cur_stage != 3 || final_key != 'a'))
    };

    if stage == 0 && obj.defend_press == 5 {
        stage = 1;
        advanced = 1;
    }
    if stage == 1 {
        if mid_press == 5 {
            stage = 2;
            advanced = 1;
        } else if object_combo_interrupted(obj, 'd', advanced) {
            stage = 0;
        }
    }
    if stage == 2 {
        if final_press == 5 {
            stage = 3;
            advanced = 1;
        } else if interrupted(obj, stage, mid_key, advanced) {
            stage = 0;
        }
    }
    if stage == 3 {
        if let Some(cur) = obj.frame_in_control(file) {
            let target = target_getter(cur) as i32;
            if target != 0 && obj.weapon_type != HEAVY_WEAPON_TYPE {
                object_frame_transition_observed(obj, slot, file, target, match_running, observer);
                if let Some(face) = override_facing {
                    obj.facing = face;
                }
                stage_setter(obj, 0);
                return;
            }
        }
        if interrupted(obj, stage, final_key, advanced) {
            stage = 0;
        }
    }
    stage_setter(obj, stage);
}

/// 1:1 Lift of `0x00412f40` (`object_combo_dja`) driven by `FileTraits::transform_policy`.
pub fn object_combo_dja(
    obj: &mut Object,
    file: &FileDef,
    traits: Option<&FileTraits>,
    match_running: bool,
    unlock_chars: i32,
) {
    object_combo_dja_observed(
        obj,
        ObjSlot(0),
        file,
        traits,
        match_running,
        unlock_chars,
        &mut NoopObserver,
    );
}

/// Observed variant of `object_combo_dja`.
pub fn object_combo_dja_observed<O: SimObserver>(
    obj: &mut Object,
    slot: ObjSlot,
    file: &FileDef,
    traits: Option<&FileTraits>,
    match_running: bool,
    unlock_chars: i32,
    observer: &mut O,
) {
    let mut advanced = 0i32;
    if obj.click_dja == 0 && obj.defend_press == 5 {
        obj.click_dja = 1;
        advanced = 1;
    }
    if obj.click_dja == 1 {
        if obj.jump_press == 5 {
            obj.click_dja = 2;
            advanced = 1;
        } else if object_combo_interrupted(obj, 'd', advanced) {
            obj.click_dja = 0;
        }
    }
    if obj.click_dja == 2 {
        if obj.attack_press == 5 {
            obj.click_dja = 3;
            advanced = 1;
        } else if object_combo_interrupted(obj, 'j', advanced) {
            obj.click_dja = 0;
        }
    }
    if obj.click_dja == 3 {
        if file.frames.get_or_blank(obj.frame_id1 as usize).is_none() {
            return;
        }
        let target = (obj.frame_in_control(file)).map_or(0, |cur| cur.hit_ja as i32);
        let gate_passed = match traits.and_then(|t| t.transform_policy.dja_hp_gate) {
            Some((gate_frame, hp_thresh)) => {
                target != gate_frame as i32 || obj.hp < hp_thresh || unlock_chars != 0
            }
            None => true,
        };
        if gate_passed {
            if target != 0 && obj.uid == -1 && obj.weapon_type != HEAVY_WEAPON_TYPE {
                object_frame_transition_observed(obj, slot, file, target, match_running, observer);
                obj.click_dja = 0;
                return;
            }
            if obj.fusion_state == 1 {
                obj.firen_counter = 0;
                return;
            }
            if object_combo_interrupted(obj, 'a', advanced) {
                obj.click_dja = 0;
            }
        }
    }
}

fn trigger_frame_sound(audio: &mut Vec<AudioEvent>, obj: &Object, file: &FileDef, fid: u32) {
    if let Some(f) = file.frames.get(fid as usize) {
        if f.sound_id >= 0 {
            audio.push(AudioEvent::ItemSound {
                world_x: obj.x,
                sound_id: f.sound_id,
            });
        }
    }
}

/// Whether `frame` costs MP, and the way out for those who have none leads straight back to it.
///
/// In the original they never get out. Only Kiba's run as a dog in NTSD (320) is like that, and
/// hardly anything hits him there. See `docs/original-parity.md`.
fn runs_in_circles_without_mp(file: &FileDef, frame: u32) -> bool {
    let get = |id: u32| file.frames.get(id as usize);
    get(frame).is_some_and(|costly| {
        costly.mp < 0 && get(costly.hit_d).is_some_and(|out| out.next.unsigned_abs() == frame)
    })
}

/// Whether `frame` takes a whole bar of MP and leads nowhere: there is nothing for whoever cannot pay
/// (`hit_d`), and the move is over at once. So it is no move that somebody pays for, but a blow.
///
/// Only the frame that Neji's strike sends its victims to in NTSD (391) is like that. In the original
/// they owe up to 1000 MP after it. See `docs/original-parity.md`.
fn takes_all_mp(frame: &FrameDef) -> bool {
    frame.mp <= -500 && frame.hit_d == 0 && frame.next == 999
}

fn deduct_frame_mp(obj: &mut Object, file: &FileDef, fid: usize, match_running: bool) {
    if !match_running {
        return;
    }
    let Some(fr) = file.frames.get(fid) else {
        return;
    };
    let cost = fr.mp;
    obj.mp -= cost;
    if obj.mp < 0 {
        obj.mp = 0;
    } else {
        obj.mp_used = obj.mp_used.wrapping_add(cost as u32);
    }
}

/// 1:1 Lift of `0x0040d960`: Per-object frame timer, sound trigger, negative MP drain, and `frame.next`.
#[allow(clippy::too_many_arguments)]
pub fn object_frame_advance(
    obj: &mut Object,
    file: &FileDef,
    traits: Option<&FileTraits>,
    audio: &mut Vec<AudioEvent>,
    mode: i32,
    obj_idx: usize,
    difficulty: i32,
    moves_cost_mp: bool,
) {
    let walk_frame = std::mem::replace(&mut obj.walk_frame, u32::MAX);
    if obj.shaking != 0 && file.obj_type != TYPE_ATTACK {
        return;
    }
    if obj.arest > 0 {
        obj.arest -= 1;
    }
    if obj.weapon_type < 0 {
        return;
    }
    if (obj.frame_id1 as usize) >= MAX_FRAMES {
        return;
    }

    let cur_cpoint_kind = file
        .frames
        .get(obj.frame_id1 as usize)
        .map(|f| f.cpoint.kind)
        .unwrap_or(0);
    if cur_cpoint_kind == 2 {
        return;
    }

    if file.obj_type == TYPE_ATTACK {
        if let Some(cur) = file.frames.get(obj.frame_id1 as usize) {
            if (cur.hit_a as i32) > 0 {
                obj.hp -= cur.hit_a as i32;
                if obj.hp < 1 {
                    obj.hp = 0;
                    obj.frame_id1 = cur.hit_d;
                }
            }
        }
    }

    if obj.blink_time > 0 {
        obj.blink_time -= 1;
    }
    if obj.blink_time < 0 {
        obj.blink_time += 1;
    }
    if obj.fall > 0 {
        obj.fall -= 1;
    }
    if obj.bdefend > 0 {
        obj.bdefend -= 1;
    }
    if obj.can_hit_flag > 0 {
        obj.can_hit_flag -= 1;
    }

    // A frame set from outside (a command, a hit, a catch, an opoint) counts this tick towards its
    // `wait`, unlike one reached through `next` below. Its own opoint therefore never fires.
    let entered = obj.frame_id1 != obj.frame_id2 && (obj.frame_id1 as usize) < MAX_FRAMES;
    let frozen = obj.is_frozen_in(obj.frame_id1);
    if entered {
        trigger_frame_sound(audio, obj, file, obj.frame_id1);
        if !frozen {
            obj.wait_counter = 0;
        }
    }
    // Deliberate exception, see `docs/original-parity.md`: a step of the walking cycle does not count,
    // or fighters whose walking frames have a short `wait` would keep falling back to standing.
    if !(entered && obj.frame_id1 == walk_frame) {
        obj.wait_counter += 1;
    }
    // Whoever has frames for ice comes out of it like this: they cannot be hit for a while, and fall.
    if obj.breaks_out() {
        obj.blink_time = 20;
    }
    if frozen && obj.wait_counter == 0 {
        obj.frame_id1 = 182;
        obj.y_velocity = -3.0;
        obj.y_position = obj.y_position.min(-2.0);
    }

    let cur_state = file
        .frames
        .get(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(0);

    // Airborne 212 strictly gated on TYPE_CHARACTER && frames[212].present. An undefined frame takes
    // the original's ungated rule, which applies to every type.
    let may_enter_212 = (file.obj_type == TYPE_CHARACTER && file.frames.is_present(212))
        || file.frames.is_blank(obj.frame_id1 as usize);
    if cur_state == STATE_STANDING && obj.y < 0 && may_enter_212 {
        obj.frame_id1 = 212;
    }

    let cur_state = file
        .frames
        .get(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(0);
    if file.obj_type == TYPE_HEAVY_WEAPON
        && cur_state == 2000
        && obj.y == 0
        && obj.x_velocity < 0.1
        && -0.1 < obj.x_velocity
    {
        obj.frame_id1 = 20;
    }

    let cur_state = file
        .frames
        .get(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(0);
    if cur_state == STATE_LYING && obj.hp < 1 {
        if (obj.clone >= 0 || obj.team == 5 || obj_idx > 19) && obj.blink_time < 1 {
            obj.blink_time = 30;
        }
        obj.wait_counter = 0;
    }
    if cur_state == 2000 {
        obj.facing = if obj.x_velocity <= 0.0 {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };
    }

    let (cur_wait, next_frame) = file
        .frames
        .get_or_blank(obj.frame_id1 as usize)
        .map(|f| (f.wait as i32, f.next))
        .unwrap_or((1, 0));

    if obj.wait_counter > cur_wait {
        obj.wait_counter = 0;
        if next_frame != 0 {
            let mut nf = next_frame;
            if nf < 0 {
                obj.facing = 1 - obj.facing;
                nf = -nf;
            }
            obj.frame_id1 = nf as u32;

            let mut airborne_from_999 = false;
            if obj.frame_id1 == 999 {
                if obj.y == 0 || file.obj_type != TYPE_CHARACTER {
                    obj.frame_id1 = 0;
                } else {
                    airborne_from_999 = file.frames.is_present(212);
                    obj.frame_id1 = if airborne_from_999 { 212 } else { 0 };
                }
            }
            if obj.frame_id1 as usize >= MAX_FRAMES {
                return;
            }

            let prev_state = file
                .frames
                .get(obj.frame_id2 as usize)
                .map(|f| f.state)
                .unwrap_or(0);
            let new_state = file
                .frames
                .get(obj.frame_id1 as usize)
                .map(|f| f.state)
                .unwrap_or(0);
            let wakeup_invuln = traits.map(|t| t.roster_meta.wakeup_invuln).unwrap_or(true);

            if prev_state == STATE_LYING
                && new_state != STATE_ICE
                && (((obj.team != 5 && obj.player_index == 0) || difficulty != 2)
                    && (((mode != 1 && mode != 4) || (obj.team != 5 && obj.player_index == 0))
                        || wakeup_invuln))
            {
                obj.blink_time = 15;
            }

            if obj.frame_id1 == 212 && !airborne_from_999 {
                obj.y_velocity = file.jump_height;
                if obj.click_right && !obj.click_left {
                    obj.x_velocity = file.jump_distance;
                } else if obj.click_left && !obj.click_right {
                    obj.x_velocity = -file.jump_distance;
                }
                if !obj.click_up {
                    if obj.click_down {
                        obj.z_velocity = file.jump_distancez;
                    }
                } else if !obj.click_down {
                    obj.z_velocity = -file.jump_distancez;
                }
            }

            trigger_frame_sound(audio, obj, file, obj.frame_id1);
            if let Some(new_fr) = file.frames.get(obj.frame_id1 as usize) {
                let fmp = new_fr.mp;
                if fmp < 0 && moves_cost_mp {
                    let mut drain = -fmp;
                    if takes_all_mp(new_fr) {
                        drain = obj.mp.clamp(0, drain);
                    }
                    // Against the cost as written, a negative number: whoever has nothing left still
                    // pays once more, and only a debt that large ends the move.
                    if obj.mp < fmp {
                        obj.frame_id1 = new_fr.hit_d;
                    } else {
                        obj.mp -= drain;
                        obj.mp_used = obj.mp_used.wrapping_add(drain as u32);
                    }
                    if let Some(cur_after) = file.frames.get(obj.frame_id1 as usize) {
                        let hd = cur_after.hit_d as i32;
                        if hd > 0 {
                            if obj.click_left
                                && !obj.click_right
                                && obj.y == 0
                                && obj.facing == FACING_RIGHT
                            {
                                obj.frame_id1 = hd as u32;
                            }
                            if !obj.click_left
                                && obj.click_right
                                && obj.y == 0
                                && obj.facing == FACING_LEFT
                            {
                                obj.frame_id1 = hd as u32;
                            }
                        }
                    }
                }
            }
        }
    }

    if obj.frame_id1 == 110 || obj.frame_id1 == 114 {
        obj.defend_lock = 3;
    }
    if obj.frame_id1 == 202 {
        obj.blink_time = 20;
    }
    obj.frame_id2 = obj.frame_id1;
}

#[inline]
fn apply_ground_drag(vel: &mut f64, friction: f64) {
    if 0.0001 < *vel {
        let nv = *vel - friction;
        *vel = if nv < 0.0001 { 0.0 } else { nv };
    } else if *vel < -0.0001 {
        let nv = *vel + friction;
        *vel = if 0.0001 < nv { 0.0 } else { nv };
    }
}

/// 1:1 Lift of `0x0040e490`: Per-object physics, velocity integration, 6 per-type gravities,
/// ground landing/bounce, `FileTraits` Hoe/Knife drag, and `a7a3cc7` Vanilla Bat rounding.
/// `edition` is the one that the object comes from.
pub fn object_physics_tick(
    obj: &mut Object,
    file: &FileDef,
    traits: Option<&FileTraits>,
    edition: Edition,
    audio: &mut Vec<AudioEvent>,
    counter_12: i32,
) {
    if obj.shaking != 0 {
        if obj.shaking > 0 {
            obj.shaking -= 1;
        }
        if obj.shaking < 0 {
            obj.shaking += 1;
        }
        return;
    }
    if obj.weapon_type < 0 {
        return;
    }
    let Some(cur) = file.frames.get_or_blank(obj.frame_id1 as usize) else {
        return;
    };
    if cur.cpoint.kind == 2 {
        return;
    }

    if (obj.x_velocity <= 0.0 || !obj.blocked_right) && (0.0 <= obj.x_velocity || !obj.blocked_left)
    {
        obj.x_position += obj.x_velocity;
    }

    // Air drag / glide via FileTraits (Knife +0.2, Hoe -0.2 in non-NTSD) + TYPE_THROW_WEAPON +0.2
    let wp = traits.map(|t| t.weapon_physics).unwrap_or_default();
    if file.obj_type == TYPE_THROW_WEAPON || wp.air_drag_factor > 0.0 {
        obj.x_position += obj.x_velocity * 0.2;
    }
    if wp.air_drag_factor < 0.0 {
        obj.x_position += obj.x_velocity * wp.air_drag_factor;
    }

    if (obj.z_velocity <= 0.0 || !obj.blocked_down) && (0.0 <= obj.z_velocity || !obj.blocked_up) {
        obj.z_position += obj.z_velocity;
    }
    obj.blocked_down = false;
    obj.blocked_up = false;
    obj.blocked_left = false;
    obj.blocked_right = false;

    if file.obj_type == TYPE_ATTACK && (cur.hit_j as i32) > 0 {
        obj.z_position += f64::from((cur.hit_j as i32) - 50);
    }

    if obj.y >= 0 {
        apply_ground_drag(&mut obj.x_velocity, 1.0);
        apply_ground_drag(&mut obj.z_velocity, 1.0);
    }

    if (file.obj_type == TYPE_THROW_WEAPON || file.obj_type == TYPE_DRINK)
        && cur.state == 1000
        && (9.0 < obj.x_velocity || obj.x_velocity < -9.0)
    {
        obj.frame_id1 = 40;
    }

    let new_y = obj.y_position + obj.y_velocity;
    obj.y_position = new_y;

    if new_y < -0.0001 {
        let ftype = file.obj_type;
        if ftype != TYPE_ATTACK {
            if ftype == TYPE_DRINK {
                obj.y_velocity += 1.133_333_333_333_333_3;
            } else if ftype == TYPE_THROW_WEAPON {
                obj.y_velocity += 0.85;
            } else if file
                .frames
                .get(obj.frame_id1 as usize)
                .map(|f| f.state == 1002)
                .unwrap_or(false)
            {
                let g = if wp.thrown_gravity != 0.85 {
                    wp.thrown_gravity
                } else {
                    0.566_666_666_666_666_7
                };
                obj.y_velocity += g;
            } else {
                obj.y_velocity += 1.7;
            }
        }

        if file.obj_type == TYPE_CHARACTER {
            let fid = obj.frame_id1 as i32;
            if file
                .frames
                .get(fid as usize)
                .map(|f| f.state == STATE_FALLING)
                .unwrap_or(false)
            {
                if fid < 185 {
                    obj.frame_id1 = if obj.y_velocity >= -8.0 {
                        if obj.y_velocity >= 1.0 {
                            if obj.y_velocity >= 8.0 {
                                183
                            } else {
                                182
                            }
                        } else {
                            181
                        }
                    } else {
                        180
                    };
                    if obj.thrown_injury < 0 {
                        obj.frame_id1 = if obj.y_velocity < 12.0 && counter_12 > 5 {
                            182
                        } else {
                            181
                        };
                    }
                } else if fid > 185 && fid < 191 {
                    obj.frame_id1 = if obj.y_velocity >= -8.0 {
                        if obj.y_velocity >= 1.0 {
                            if obj.y_velocity >= 8.0 {
                                189
                            } else {
                                188
                            }
                        } else {
                            187
                        }
                    } else {
                        186
                    };
                }
            }
            if file
                .frames
                .get(obj.frame_id1 as usize)
                .map(|f| f.state == STATE_BURNING)
                .unwrap_or(false)
                && obj.frame_id1 < 205
                && obj.y_velocity > 1.0
            {
                obj.frame_id1 = 205;
            }
        }
    } else if let Some(cur_fr) = file.frames.get_or_blank(obj.frame_id1 as usize) {
        if cur_fr.cpoint.kind != 2 {
            let ftype = file.obj_type;
            if ftype == TYPE_CHARACTER {
                let state = obj.state_in(obj.frame_id1, cur_fr.state);
                if 0.0001 < new_y && 0.0001 < obj.y_velocity && state == STATE_ICE {
                    if 17.0 < obj.y_velocity || 9.0 < obj.x_velocity || obj.x_velocity < -9.0 {
                        if obj.armor_multiplier == 0 {
                            obj.hp -= 10;
                        } else {
                            obj.hp += (-1000i64 / i64::from(obj.armor_multiplier)) as i32;
                        }
                        obj.y_position = 0.0;
                        obj.y_velocity = -3.5;
                        obj.x_velocity = obj.x_velocity.clamp(-7.0, 7.0);
                        obj.frame_id1 = 185;
                    } else {
                        obj.y_position = 0.0;
                        obj.y_velocity = 0.0;
                        obj.x_velocity /= 3.0;
                    }
                }

                let cur_state = file
                    .frames
                    .get(obj.frame_id1 as usize)
                    .map(|f| f.state)
                    .unwrap_or(0);
                let mut crouch_land = false;
                let mut land_frame = obj.frame_id1;
                if obj.y_position > 0.0 && obj.y_velocity == 0.0 && obj.frame_id1 == 212 {
                    land_frame = 212;
                    crouch_land = true;
                } else if 0.0001 < obj.y_position
                    && 0.0001 < obj.y_velocity
                    && cur_state != STATE_FALLING
                    && cur_state != STATE_BURNING
                {
                    land_frame = obj.frame_id1;
                    crouch_land = true;
                }

                if crouch_land {
                    obj.y_position = 0.0;
                    obj.y_velocity = 0.0;
                    obj.x_velocity /= 3.0;
                    let st = file
                        .frames
                        .get(land_frame as usize)
                        .map(|f| f.state)
                        .unwrap_or(0);
                    obj.frame_id1 = if st == 100 {
                        94
                    } else if land_frame == 212 || st == STATE_ROWING {
                        215
                    } else {
                        219
                    };
                    obj.wait_counter = 0;
                } else if 0.0001 < obj.y_position
                    && 0.0001 < obj.y_velocity
                    && (cur_state == STATE_FALLING || cur_state == STATE_BURNING)
                {
                    audio.push(AudioEvent::FixedSound {
                        world_x: obj.x,
                        fixed_id: 6,
                    });
                    let mut dmg = obj.thrown_injury;
                    if dmg != 0 {
                        if dmg < 0 {
                            dmg = -dmg;
                        }
                        if obj.armor_multiplier > 0 {
                            dmg = (dmg * 100) / (obj.armor_multiplier as i32);
                        }
                        obj.hp -= dmg;
                        obj.dark_hp -= dmg;
                        obj.thrown_injury = 0;
                    }
                    if 11.0 < obj.y_velocity
                        || 9.0 < obj.x_velocity
                        || obj.x_velocity < -9.0
                        || cur_state == STATE_BURNING
                    {
                        obj.y_position = 0.0;
                        obj.y_velocity = -3.5;
                        obj.x_velocity = obj.x_velocity.clamp(-7.0, 7.0);
                        obj.frame_id1 = if obj.frame_id1 < 186 || cur_state == STATE_BURNING {
                            185
                        } else {
                            191
                        };
                    } else {
                        obj.y_position = 0.0;
                        obj.y_velocity = 0.0;
                        obj.wait_counter = 0;
                        obj.frame_id1 = if obj.frame_id1 > 185 { 231 } else { 230 };
                        obj.x_velocity /= 3.0;
                    }
                }
            } else if ftype == TYPE_LIGHT_WEAPON {
                if 0.0001 < new_y && 0.0001 < obj.y_velocity {
                    obj.y_position = 0.0;
                    obj.weapon_hp -= file.weapon_drop_hurt;
                    if obj.y_velocity <= 9.9 {
                        obj.frame_id1 = if cur_fr.state == 1002 { 70 } else { 60 };
                        obj.y_velocity = 0.0;
                        obj.wait_counter = 0;
                        obj.x_velocity *= 0.5;
                    } else if cur_fr.state == 1002 {
                        obj.frame_id1 = 7;
                        obj.y_velocity = -8.0;
                        obj.facing = 1 - obj.facing;
                        obj.x_velocity *= 0.5;
                        if file.weapon_drop_sound_id >= 0 {
                            audio.push(AudioEvent::ItemSound {
                                world_x: obj.x,
                                sound_id: file.weapon_drop_sound_id,
                            });
                        }
                    } else {
                        obj.frame_id1 = 60;
                        obj.y_velocity = 0.0;
                        obj.wait_counter = 0;
                        obj.x_velocity *= 0.5;
                    }
                }
            } else if ftype == TYPE_THROW_WEAPON || ftype == TYPE_DRINK {
                if 0.0001 < new_y && 0.0001 < obj.y_velocity {
                    obj.weapon_hp -= file.weapon_drop_hurt;
                    if file.obj_type == TYPE_DRINK && obj.hp < 1 {
                        obj.weapon_hp = -1;
                    }
                    obj.y_position = 0.0;
                    if (obj.y_velocity <= 8.5 && -10.0 <= obj.x_velocity && obj.x_velocity <= 10.0)
                        || (cur_fr.state != 1002 && cur_fr.state != 1000)
                    {
                        obj.y_velocity = 0.0;
                        obj.wait_counter = 0;
                        obj.x_velocity *= 0.7;
                        obj.frame_id1 = if cur_fr.state == 1002 { 70 } else { 60 };
                    } else {
                        obj.frame_id1 = 0;
                        obj.y_velocity = (obj.y_velocity * -0.7).max(-10.0);
                        obj.x_velocity *= 0.7;
                        if file.weapon_drop_sound_id >= 0 {
                            audio.push(AudioEvent::ItemSound {
                                world_x: obj.x,
                                sound_id: file.weapon_drop_sound_id,
                            });
                        }
                    }
                }
            } else if ftype == TYPE_HEAVY_WEAPON {
                if 0.0001 < new_y {
                    obj.weapon_hp -= 1;
                    obj.y_position = 0.0;
                    if 9.0 < obj.y_velocity {
                        if file.weapon_drop_sound_id >= 0 {
                            audio.push(AudioEvent::ItemSound {
                                world_x: obj.x,
                                sound_id: file.weapon_drop_sound_id,
                            });
                        }
                        obj.y_velocity = -5.0;
                        obj.facing = 1 - obj.facing;
                        obj.x_velocity *= 0.5;
                    } else {
                        obj.weapon_hp = (obj.weapon_hp - file.weapon_drop_hurt).max(0);
                        obj.frame_id1 = 20;
                        obj.y_velocity = 0.0;
                        obj.wait_counter = 0;
                        obj.x_velocity *= 0.5;
                    }
                }
            } else if file.original_id == BROKEN_WEAPON_DAT && -0.0001 < new_y {
                obj.y_position = 0.0;
                obj.frame_id1 = 101;
                obj.y_velocity = 0.0;
                obj.wait_counter = 0;
                obj.x_velocity = 0.0;
            }
        }
    }

    // round_vanilla_bat_motion (a7a3cc7): quantize displacement from last collision coord for Vanilla Bat
    if file.original_id == BAT_CHASE_DAT && edition == Edition::Vanilla {
        obj.x += (obj.x_position - f64::from(obj.x)).round() as i32;
    } else {
        obj.x = obj.x_position as i32;
    }
    obj.y = obj.y_position as i32;
    obj.z = obj.z_position as i32;

    if file
        .frames
        .get(obj.frame_id1 as usize)
        .map(|f| f.state != STATE_FALLING)
        .unwrap_or(true)
    {
        obj.thrown_injury = 0;
    }
}

/// Whether `obj` sits on an undefined frame that the blank-frame rules can never move it off.
///
/// The original keeps such an object for the rest of the match: nothing to draw, hit or pick up,
/// just its shadow. A blank frame has no `next`, so the only ways back to a defined frame are
/// landing, the airborne jump to frame 212, and characters reacting to input.
pub(crate) fn object_is_stranded(obj: &Object, file: &FileDef) -> bool {
    const REST: f64 = 0.0001;

    // A holder sets the frame of its weapon, and a pending hit may still launch the object.
    if !file.frames.is_blank(obj.frame_id1 as usize)
        || file.obj_type == TYPE_CHARACTER
        || obj.weapon_type < 0
        || obj.shaking != 0
        || obj.attacks != 0
        || (obj.y < 0 && file.frames.is_present(212))
    {
        return false;
    }

    match file.obj_type {
        TYPE_LIGHT_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK => {
            obj.y_position >= -REST && obj.y_velocity.abs() <= REST
        }
        TYPE_HEAVY_WEAPON => obj.y_position.abs() <= REST && obj.y_velocity.abs() <= REST,
        // Neither projectiles nor effects land, except shards, which come to rest on frame 101.
        _ => file.original_id != BROKEN_WEAPON_DAT || !file.frames.is_present(101),
    }
}

fn step_grid_walk_cycle(obj: &mut Object, frame_rate: i32, base_frame: u32, peak_offset: u32) {
    let mc = ((obj.move_counter as i32) + 1) % (frame_rate * 6);
    obj.move_counter = mc as u32;
    obj.frame_id1 = if mc < frame_rate * 4 {
        (mc / frame_rate) as u32 + base_frame
    } else {
        base_frame + peak_offset - (mc / frame_rate) as u32
    };
    obj.walk_frame = obj.frame_id1;
}

fn step_grid_run_cycle(obj: &mut Object, frame_rate: i32, base_frame: u32) {
    let mc = ((obj.move_counter as i32) + 1) % (frame_rate * 4);
    obj.move_counter = mc as u32;
    obj.frame_id1 = if mc < frame_rate * 3 {
        (mc / frame_rate) as u32 + base_frame
    } else {
        base_frame + 1
    };
}

/// 1:1 Lift of `0x00413080`: Master per-object input/state tick & 9-combo dispatcher.
#[allow(clippy::too_many_arguments)]
pub fn object_input_tick(
    obj: &mut Object,
    file: &FileDef,
    traits: Option<&FileTraits>,
    rng: &mut Lf2Prng,
    audio: &mut Vec<AudioEvent>,
    match_running: bool,
    unlock_chars: i32,
) {
    object_input_tick_observed(
        obj,
        ObjSlot(0),
        file,
        traits,
        rng,
        audio,
        match_running,
        unlock_chars,
        &mut NoopObserver,
    );
}

/// Observed variant of `object_input_tick` firing `SimObserver::on_frame_enter` (QA hooks #1..#3).
#[allow(clippy::too_many_arguments)]
pub fn object_input_tick_observed<O: SimObserver>(
    obj: &mut Object,
    slot: ObjSlot,
    file: &FileDef,
    traits: Option<&FileTraits>,
    rng: &mut Lf2Prng,
    audio: &mut Vec<AudioEvent>,
    match_running: bool,
    unlock_chars: i32,
    observer: &mut O,
) {
    obj.walk_frame = u32::MAX;
    if (obj.frame_id1 as usize) >= MAX_FRAMES {
        return;
    }

    if obj.right_press > 0 {
        obj.right_press -= 1;
    }
    if obj.left_press > 0 {
        obj.left_press -= 1;
    }
    if obj.up_press > 0 {
        obj.up_press -= 1;
    }
    if obj.down_press > 0 {
        obj.down_press -= 1;
    }
    if obj.jump_press > 0 {
        obj.jump_press -= 1;
    }
    if obj.attack_press > 0 {
        obj.attack_press -= 1;
    }
    if obj.defend_press > 0 {
        obj.defend_press -= 1;
    }
    if obj.defend_lock > 0 {
        obj.defend_lock -= 1;
    }

    if !obj.holding_right && obj.click_right {
        obj.right_press = 5;
        object_input_history_push(obj, 6);
    }
    if !obj.holding_left && obj.click_left {
        obj.left_press = 5;
        object_input_history_push(obj, 4);
    }
    if !obj.holding_up && obj.click_up {
        obj.up_press = 5;
        object_input_history_push(obj, 8);
    }
    if !obj.holding_down && obj.click_down {
        obj.down_press = 5;
        object_input_history_push(obj, 2);
    }
    if !obj.holding_defend && obj.click_defend {
        obj.defend_press = 5;
        object_input_history_push(obj, 9);
    }
    if !obj.holding_jump && obj.click_jump {
        obj.jump_press = 5;
        object_input_history_push(obj, 0);
    }
    if !obj.holding_attack && obj.click_attack {
        obj.attack_press = 5;
        object_input_history_push(obj, 5);
    }

    // 9 special-move combos (0x00412800..0x00412f40)
    let paired = traits.is_some_and(|t| t.paired_combo_inputs);
    let (rp, ap) = (obj.right_press, obj.attack_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_dra,
        |o, v| o.click_dra = v,
        rp,
        'R',
        ap,
        'a',
        |f| f.hit_fa,
        Some(FACING_RIGHT),
        match_running,
        paired,
        observer,
    );
    let (lp, ap) = (obj.left_press, obj.attack_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_dla,
        |o, v| o.click_dla = v,
        lp,
        'L',
        ap,
        'a',
        |f| f.hit_fa,
        Some(FACING_LEFT),
        match_running,
        paired,
        observer,
    );
    let (up, ap) = (obj.up_press, obj.attack_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_dua,
        |o, v| o.click_dua = v,
        up,
        'U',
        ap,
        'a',
        |f| f.hit_ua,
        None,
        match_running,
        paired,
        observer,
    );
    let (dp, ap) = (obj.down_press, obj.attack_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_dda,
        |o, v| o.click_dda = v,
        dp,
        'D',
        ap,
        'a',
        |f| f.hit_da,
        None,
        match_running,
        paired,
        observer,
    );
    let (rp, jp) = (obj.right_press, obj.jump_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_drj,
        |o, v| o.click_drj = v,
        rp,
        'R',
        jp,
        'j',
        |f| f.hit_fj,
        Some(FACING_RIGHT),
        match_running,
        paired,
        observer,
    );
    let (lp, jp) = (obj.left_press, obj.jump_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_dlj,
        |o, v| o.click_dlj = v,
        lp,
        'L',
        jp,
        'j',
        |f| f.hit_fj,
        Some(FACING_LEFT),
        match_running,
        paired,
        observer,
    );
    let (up, jp) = (obj.up_press, obj.jump_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_duj,
        |o, v| o.click_duj = v,
        up,
        'U',
        jp,
        'j',
        |f| f.hit_uj,
        None,
        match_running,
        paired,
        observer,
    );
    let (dp, jp) = (obj.down_press, obj.jump_press);
    run_standard_combo(
        obj,
        slot,
        file,
        |o| o.click_ddj,
        |o, v| o.click_ddj = v,
        dp,
        'D',
        jp,
        'j',
        |f| f.hit_dj,
        None,
        match_running,
        paired,
        observer,
    );
    object_combo_dja_observed(
        obj,
        slot,
        file,
        traits,
        match_running,
        unlock_chars,
        observer,
    );

    if let Some(cur) = obj.frame_in_control(file) {
        // Whoever owes MP cannot even go to a frame that costs nothing. Here that would be for good.
        let debt = if runs_in_circles_without_mp(file, obj.frame_id1) {
            obj.mp.min(0)
        } else {
            0
        };
        obj.mp -= debt;
        if cur.hit_a == 0
            || obj.attack_press <= obj.defend_press
            || obj.attack_press <= obj.jump_press
        {
            if cur.hit_d == 0
                || obj.defend_press <= obj.attack_press
                || obj.defend_press <= obj.jump_press
            {
                if cur.hit_j != 0
                    && obj.attack_press < obj.jump_press
                    && obj.defend_press < obj.jump_press
                {
                    object_frame_transition_observed(
                        obj,
                        slot,
                        file,
                        cur.hit_j as i32,
                        match_running,
                        observer,
                    );
                    obj.jump_press = 0;
                }
            } else {
                object_frame_transition_observed(
                    obj,
                    slot,
                    file,
                    cur.hit_d as i32,
                    match_running,
                    observer,
                );
                obj.defend_press = 0;
            }
        } else {
            object_frame_transition_observed(
                obj,
                slot,
                file,
                cur.hit_a as i32,
                match_running,
                observer,
            );
            obj.attack_press = 0;
        }
        obj.mp += debt;
    }

    if obj.frame_id1 == 110 {
        if obj.click_right {
            obj.facing = FACING_RIGHT;
        }
        if obj.click_left {
            obj.facing = FACING_LEFT;
        }
    }

    if let Some(cur) = file.frames.get(obj.frame_id1 as usize) {
        if cur.state == 301 || cur.state == STATE_FIRE_RUN {
            if obj.click_up && !obj.click_down && obj.y == 0 {
                obj.z_velocity = -file.running_speedz;
            }
            if obj.click_down && !obj.click_up && obj.y == 0 {
                obj.z_velocity = file.running_speedz;
            }
        }
    }

    let wtype = obj.weapon_type;
    // Defend puts the bottle down.
    if obj.drinks_in(obj.frame_id1) && obj.click_defend && obj.defend_press > 0 {
        obj.wait_counter = 0;
    }
    let state_now = file
        .frames
        .get_or_blank(obj.frame_id1 as usize)
        .map_or(u32::MAX, |f| obj.state_in(obj.frame_id1, f.state));

    if wtype != HEAVY_WEAPON_TYPE && (state_now == STATE_STANDING || state_now == STATE_WALKING) {
        if obj.dash_counter > 0 {
            obj.dash_counter -= 1;
        }
        if obj.dash_counter < 0 {
            obj.dash_counter += 1;
        }
        let wfr = if file.walking_frame_rate > 0 {
            file.walking_frame_rate as i32
        } else {
            1
        };

        if obj.click_right && !obj.click_left && obj.y == 0 {
            if obj.facing == FACING_LEFT {
                obj.dash_counter = 0;
            }
            obj.facing = FACING_RIGHT;
            step_grid_walk_cycle(obj, wfr, 5, 6);
            obj.x_velocity = file.walking_speed;
            if !obj.holding_right {
                obj.dash_counter += 10;
            }
            if obj.dash_counter > 10 {
                obj.frame_id1 = 9;
                obj.move_counter = 0;
                obj.dash_counter = 0;
            }
        }
        if !obj.click_right && obj.click_left && obj.y == 0 {
            if obj.facing == FACING_RIGHT {
                obj.dash_counter = 0;
            }
            obj.facing = FACING_LEFT;
            step_grid_walk_cycle(obj, wfr, 5, 6);
            obj.x_velocity = -file.walking_speed;
            if !obj.holding_left {
                obj.dash_counter -= 10;
            }
            if obj.dash_counter < -10 {
                obj.frame_id1 = 9;
                obj.move_counter = 0;
                obj.dash_counter = 0;
            }
        }
        if obj.click_up && !obj.click_down && obj.y == 0 {
            if (!obj.click_left && !obj.click_right) || (obj.click_left && obj.click_right) {
                step_grid_walk_cycle(obj, wfr, 5, 6);
            }
            obj.z_velocity = -file.walking_speedz;
            obj.x_velocity /= 1.4;
        }
        if obj.click_down && !obj.click_up && obj.y == 0 {
            if (!obj.click_left && !obj.click_right) || (obj.click_left && obj.click_right) {
                step_grid_walk_cycle(obj, wfr, 5, 6);
            }
            obj.z_velocity = file.walking_speedz;
            obj.x_velocity /= 1.4;
        }

        if obj.click_attack && obj.attack_press > 0 {
            obj.dash_counter = 0;
            obj.wait_counter = 0;
            if wtype == 0 {
                if obj.can_hit_flag < 1 {
                    let r = rng.next(0x82, 2);
                    let fid = ((r + 12) * 5) as usize;
                    obj.frame_id1 = fid as u32;
                    deduct_frame_mp(obj, file, fid, match_running);
                } else {
                    obj.frame_id1 = 70;
                }
            } else if wtype % 100 == 1 {
                if wtype == 101
                    && (obj.click_right || obj.click_left || obj.click_up || obj.click_down)
                {
                    obj.frame_id1 = 45;
                } else if wtype == 101 {
                    obj.frame_id1 = ((rng.next(0x83, 2) + 4) * 5) as u32;
                } else {
                    obj.frame_id1 = ((rng.next(0x84, 2) + 4) * 5) as u32;
                }
            } else if wtype == TYPE_THROW_WEAPON as i32 {
                obj.frame_id1 = 45;
            } else if wtype == TYPE_DRINK as i32 {
                obj.frame_id1 = 55;
            }
        }
        if obj.click_jump && obj.jump_press > 0 {
            obj.wait_counter = 0;
            obj.dash_counter = 0;
            obj.frame_id1 = 210;
        }
        if obj.click_defend && obj.defend_lock == 0 && obj.defend_press > 0 {
            obj.dash_counter = 0;
            obj.wait_counter = 0;
            obj.frame_id1 = 110;
        }
    }

    let state_now = file
        .frames
        .get_or_blank(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(u32::MAX);
    if obj.weapon_type == HEAVY_WEAPON_TYPE
        && (state_now == STATE_STANDING || state_now == STATE_WALKING)
    {
        if obj.dash_counter > 0 {
            obj.dash_counter -= 1;
        }
        if obj.dash_counter < 0 {
            obj.dash_counter += 1;
        }
        if obj.frame_id1 < 12 {
            obj.frame_id1 = 12;
        }
        let wfr = if file.walking_frame_rate > 0 {
            file.walking_frame_rate as i32
        } else {
            1
        };

        if obj.click_right && !obj.click_left && obj.y == 0 {
            if obj.facing == FACING_LEFT {
                obj.dash_counter = 0;
            }
            obj.facing = FACING_RIGHT;
            step_grid_walk_cycle(obj, wfr, 12, 6);
            obj.x_velocity = file.heavy_walking_speed;
            if !obj.holding_right {
                obj.dash_counter += 10;
            }
            if obj.dash_counter > 10 {
                obj.frame_id1 = 16;
                obj.move_counter = 0;
                obj.dash_counter = 0;
            }
        }
        if !obj.click_right && obj.click_left && obj.y == 0 {
            if obj.facing == FACING_RIGHT {
                obj.dash_counter = 0;
            }
            obj.facing = FACING_LEFT;
            step_grid_walk_cycle(obj, wfr, 12, 6);
            obj.x_velocity = -file.heavy_walking_speed;
            if !obj.holding_left {
                obj.dash_counter -= 10;
            }
            if obj.dash_counter < -10 {
                obj.frame_id1 = 16;
                obj.move_counter = 0;
                obj.dash_counter = 0;
            }
        }
        if obj.click_up && !obj.click_down && obj.y == 0 {
            if (!obj.click_left && !obj.click_right) || (obj.click_left && obj.click_right) {
                step_grid_walk_cycle(obj, wfr, 12, 6);
            }
            obj.z_velocity = -file.heavy_walking_speedz;
            obj.x_velocity /= 1.4;
        }
        if obj.click_down && !obj.click_up && obj.y == 0 {
            if (!obj.click_left && !obj.click_right) || (obj.click_left && obj.click_right) {
                step_grid_walk_cycle(obj, wfr, 12, 6);
            }
            obj.z_velocity = file.heavy_walking_speedz;
            obj.x_velocity /= 1.4;
        }
        if obj.click_attack && obj.attack_press > 0 {
            obj.dash_counter = 0;
            obj.wait_counter = 0;
            obj.frame_id1 = 50;
        }
    }

    let state_now = file
        .frames
        .get_or_blank(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(u32::MAX);
    if state_now == STATE_JUMPING && obj.y < 0 {
        if obj.click_right && !obj.click_left {
            obj.facing = FACING_RIGHT;
        }
        if obj.click_left && !obj.click_right {
            obj.facing = FACING_LEFT;
        }
        if obj.click_attack {
            if wtype == 0 {
                obj.wait_counter = 0;
                obj.frame_id1 = 80;
                deduct_frame_mp(obj, file, 80, match_running);
            } else if wtype % 100 == 1 {
                obj.wait_counter = 0;
                obj.frame_id1 =
                    if !obj.click_left && !obj.click_right && !obj.click_up && !obj.click_down {
                        30
                    } else {
                        52
                    };
            } else if wtype == TYPE_THROW_WEAPON as i32 || wtype == TYPE_DRINK as i32 {
                obj.frame_id1 = 52;
            }
        }
    }

    let state_now = file
        .frames
        .get_or_blank(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(u32::MAX);
    if state_now == STATE_RUNNING && wtype != HEAVY_WEAPON_TYPE {
        obj.wait_counter = 0;
        let rfr = if file.running_frame_rate > 0 {
            file.running_frame_rate as i32
        } else {
            1
        };
        step_grid_run_cycle(obj, rfr, 9);

        if obj.facing == FACING_RIGHT {
            obj.x_velocity = file.running_speed;
            if obj.click_left {
                obj.frame_id1 = 218;
            }
        }
        if obj.facing == FACING_LEFT {
            obj.x_velocity = -file.running_speed;
            if obj.click_right {
                obj.frame_id1 = 218;
            }
        }
        if obj.click_up && !obj.click_down && obj.y == 0 {
            obj.z_velocity = -file.running_speedz;
            obj.x_velocity /= 1.2;
        }
        if !obj.click_up && obj.click_down && obj.y == 0 {
            obj.z_velocity = file.running_speedz;
            obj.x_velocity /= 1.2;
        }

        if obj.click_attack && obj.attack_press > 0 {
            if wtype == 0 {
                if !match_running {
                    obj.frame_id1 = 85;
                    observer.on_frame_enter(slot, 85);
                } else if let Some(f85) = file.frames.get_or_blank(85) {
                    if f85.mp <= obj.mp {
                        obj.mp -= f85.mp;
                        obj.mp_used = obj.mp_used.wrapping_add(f85.mp as u32);
                        obj.frame_id1 = 85;
                        observer.on_frame_enter(slot, 85);
                    }
                }
            } else if wtype % 100 == 1 {
                obj.frame_id1 =
                    if !obj.click_left && !obj.click_right && !obj.click_up && !obj.click_down {
                        35
                    } else {
                        45
                    };
            } else if obj.weapon_type == TYPE_THROW_WEAPON as i32 {
                obj.frame_id1 = 45;
            } else if obj.weapon_type == TYPE_DRINK as i32 {
                obj.frame_id1 =
                    if !obj.click_left && !obj.click_right && !obj.click_up && !obj.click_down {
                        55
                    } else {
                        45
                    };
            }
        }
        if obj.click_defend && obj.defend_press > 0 {
            obj.frame_id1 = 102;
        }
        if obj.click_jump && obj.jump_press > 0 {
            audio.push(AudioEvent::FixedSound {
                world_x: obj.x,
                fixed_id: 7,
            });
            obj.dash_counter = 0;
            obj.frame_id1 = 213;
            obj.x_velocity = f64::from(i32::from(obj.facing) * -2 + 1) * file.dash_distance;
            obj.y_velocity = file.dash_height;
            if !obj.click_up {
                if obj.click_down {
                    obj.z_velocity = file.dash_distancez;
                }
            } else if !obj.click_down {
                obj.z_velocity = -file.dash_distancez;
            }
        }
    }

    let state_now = file
        .frames
        .get_or_blank(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(u32::MAX);
    if state_now == STATE_RUNNING && obj.weapon_type == HEAVY_WEAPON_TYPE {
        obj.wait_counter = 0;
        let rfr = if file.running_frame_rate > 0 {
            file.running_frame_rate as i32
        } else {
            1
        };
        step_grid_run_cycle(obj, rfr, 16);

        if obj.facing == FACING_RIGHT {
            obj.x_velocity = file.heavy_running_speed;
            if obj.click_left {
                obj.frame_id1 = 19;
            }
        }
        if obj.facing == FACING_LEFT {
            obj.x_velocity = -file.heavy_running_speed;
            if obj.click_right {
                obj.frame_id1 = 19;
            }
        }
        if obj.click_up && !obj.click_down && obj.y == 0 {
            obj.z_velocity = -file.heavy_running_speedz;
            obj.x_velocity /= 1.2;
        }
        if !obj.click_up && obj.click_down && obj.y == 0 {
            obj.z_velocity = file.heavy_running_speedz;
            obj.x_velocity /= 1.2;
        }
        if obj.click_attack && obj.attack_press > 0 {
            obj.frame_id1 = 50;
        }
    }

    if obj.frame_id1 == 215 {
        if obj.click_defend && obj.defend_press > 0 {
            obj.frame_id1 = 102;
        }
        if obj.click_jump {
            if (obj.click_right || 0.001 < obj.x_velocity) && obj.jump_press > 0 {
                audio.push(AudioEvent::FixedSound {
                    world_x: obj.x,
                    fixed_id: 7,
                });
                obj.frame_id1 = u32::from(obj.facing) + 213;
                obj.dash_counter = 0;
                obj.x_velocity = file.dash_distance;
                obj.y_velocity = file.dash_height;
            }
            if (obj.click_left || obj.x_velocity < -0.001) && obj.jump_press > 0 {
                audio.push(AudioEvent::FixedSound {
                    world_x: obj.x,
                    fixed_id: 7,
                });
                obj.frame_id1 = 214 - u32::from(obj.facing);
                obj.dash_counter = 0;
                obj.x_velocity = -file.dash_distance;
                obj.y_velocity = file.dash_height;
            }
        }
        if !obj.click_up {
            if obj.click_down {
                obj.z_velocity = file.dash_distancez;
            }
        } else if !obj.click_down {
            obj.z_velocity = -file.dash_distancez;
        }
    }

    if (obj.frame_id1 == 182 || obj.frame_id1 == 188)
        && obj.thrown_injury >= 0
        && obj.click_jump
        && obj.jump_press > 0
        && obj.hp > 0
    {
        obj.frame_id1 = if (obj.facing == FACING_RIGHT && obj.x_velocity <= 0.0)
            || (obj.facing == FACING_LEFT && obj.x_velocity >= 0.0)
        {
            100
        } else {
            108
        };
        obj.wait_counter = 0;
        if file.rowing_height < obj.y_velocity {
            obj.y_velocity = file.rowing_height;
        }
        if 1.0 <= obj.x_velocity || obj.x_velocity <= -1.0 {
            obj.x_velocity = if obj.x_velocity <= 0.0 {
                -file.rowing_distance
            } else {
                file.rowing_distance
            };
        } else {
            obj.x_velocity = if obj.facing == FACING_LEFT {
                file.rowing_distance
            } else {
                -file.rowing_distance
            };
        }
    }

    let state_now = file
        .frames
        .get_or_blank(obj.frame_id1 as usize)
        .map(|f| f.state)
        .unwrap_or(u32::MAX);
    if state_now == STATE_DASHING {
        if obj.click_right && !obj.click_left {
            obj.facing = FACING_RIGHT;
        }
        if obj.facing == FACING_RIGHT && obj.frame_id1 != 217 && obj.x_velocity < 0.0 {
            obj.frame_id1 = 214;
        }
        if obj.facing == FACING_RIGHT && obj.frame_id1 != 216 && 0.0 < obj.x_velocity {
            obj.frame_id1 = 213;
        }
        if obj.click_left && !obj.click_right {
            obj.facing = FACING_LEFT;
        }
        if obj.facing == FACING_LEFT {
            if obj.frame_id1 != 217 && 0.0 < obj.x_velocity {
                obj.frame_id1 = 214;
            }
            if obj.frame_id1 != 216 && obj.x_velocity < 0.0 {
                obj.frame_id1 = 213;
            }
        }
        if ((0.0 < obj.x_velocity && obj.facing == FACING_RIGHT)
            || (obj.x_velocity < 0.0 && obj.facing == FACING_LEFT))
            && obj.click_attack
        {
            let wt = obj.weapon_type;
            if wt == 0 {
                if !match_running {
                    obj.frame_id1 = 90;
                } else if let Some(f90) = file.frames.get_or_blank(90) {
                    if f90.mp <= obj.mp {
                        obj.mp -= f90.mp;
                        obj.mp_used = obj.mp_used.wrapping_add(f90.mp as u32);
                        obj.frame_id1 = 90;
                    }
                }
            } else if (wt % 100 == 1)
                || ((wt == TYPE_THROW_WEAPON as i32 || wt == TYPE_DRINK as i32)
                    && (obj.click_left || obj.click_right || obj.click_up || obj.click_down))
            {
                obj.frame_id1 = if wt == TYPE_THROW_WEAPON as i32 || wt == TYPE_DRINK as i32 {
                    52
                } else {
                    40
                };
                obj.wait_counter = 0;
                obj.y_velocity -= 1.0;
            }
        }
    }

    if let Some(f) = obj.frame_in_control(file) {
        if f.dvx < 501 {
            let dvx = f64::from(f.dvx);
            if f.dvx > 0 && obj.x_velocity < dvx && obj.facing == FACING_RIGHT {
                obj.x_velocity = dvx;
            }
            if f.dvx > 0 && -obj.x_velocity < dvx && obj.facing == FACING_LEFT {
                obj.x_velocity = -dvx;
            }
            if f.dvx < 0 && dvx < obj.x_velocity && obj.facing == FACING_RIGHT {
                obj.x_velocity = dvx;
            }
            if f.dvx < 0 && dvx < -obj.x_velocity && obj.facing == FACING_LEFT {
                obj.x_velocity = -dvx;
            }
        } else {
            obj.x_velocity = f64::from(f.dvx - 550);
        }

        if f.dvy != 0 {
            obj.y_velocity = if f.dvy < 501 {
                f64::from(f.dvy) + obj.y_velocity
            } else {
                f64::from(f.dvy - 550)
            };
        }

        if f.dvz != 0 {
            if f.dvz > 500 {
                obj.z_velocity = f64::from(f.dvz - 550);
                return;
            }
            if obj.click_up && obj.down_press <= obj.up_press {
                obj.z_velocity = -f64::from(f.dvz);
            }
            if obj.click_down && obj.up_press <= obj.down_press {
                obj.z_velocity = f64::from(f.dvz);
            }
        }
    }
}

/// Applies an `InputState` snapshot and runs `object_input_tick`.
#[allow(clippy::too_many_arguments)]
pub fn object_handle_input(
    obj: &mut Object,
    file: &FileDef,
    traits: Option<&FileTraits>,
    rng: &mut Lf2Prng,
    audio: &mut Vec<AudioEvent>,
    input: InputState,
    match_running: bool,
    unlock_chars: i32,
) {
    object_handle_input_observed(
        obj,
        ObjSlot(0),
        file,
        traits,
        rng,
        audio,
        input,
        match_running,
        unlock_chars,
        &mut NoopObserver,
    );
}

/// Observed variant of `object_handle_input`.
#[allow(clippy::too_many_arguments)]
pub fn object_handle_input_observed<O: SimObserver>(
    obj: &mut Object,
    slot: ObjSlot,
    file: &FileDef,
    traits: Option<&FileTraits>,
    rng: &mut Lf2Prng,
    audio: &mut Vec<AudioEvent>,
    input: InputState,
    match_running: bool,
    unlock_chars: i32,
    observer: &mut O,
) {
    obj.latch_holding_from_click();
    obj.click_up = input.up;
    obj.click_down = input.down;
    obj.click_left = input.left;
    obj.click_right = input.right;
    obj.click_attack = input.attack;
    obj.click_jump = input.jump;
    obj.click_defend = input.defend;
    object_input_tick_observed(
        obj,
        slot,
        file,
        traits,
        rng,
        audio,
        match_running,
        unlock_chars,
        observer,
    );
}

/// 1:1 Lift of `0x00419380`: Per-frame `frame_id4`/`arest` reset, pairwise `vrest` decrement,
/// active-slot X-sweep broadphase -> `does_attack_success`, and internal `world_process_firzen_fusion`.
pub fn world_step_collisions(pool: &mut ObjectPool, db: &AssetDb, rng: &mut Lf2Prng, mode: u32) {
    let mut live_indices = Vec::with_capacity(64);
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        live_indices.push(i);
        let fidx = pool.slots[i].file_idx;
        let Some(file) = db.file(fidx) else {
            continue;
        };
        let fid1 = pool.slots[i].frame_id1;
        pool.slots[i].frame_id4 = fid1;
        if let Some(f1) = file.frames.get_or_blank(fid1 as usize) {
            if f1.itrs(&file.frames).is_empty() {
                pool.slots[i].arest = 0;
            } else if f1.state == 1001 {
                let hid = pool.slots[i].holder_id;
                if hid >= 0 && (hid as usize) < MAX_OBJECTS {
                    let h = &pool.slots[hid as usize];
                    if let Some(hf) = db.file(h.file_idx) {
                        if let Some(hf1) = hf.frames.get_or_blank(h.frame_id1 as usize) {
                            if hf1.wpoint.attacking == 0 {
                                pool.slots[i].arest = 0;
                            }
                        }
                    }
                }
            }
        }
    }

    // Decrement vrest_of_objects across live pairs (identical to O(400^2) loop, only touches active slots)
    for idx_a in 0..live_indices.len() {
        let i = live_indices[idx_a];
        for &j in &live_indices[(idx_a + 1)..] {
            if (pool.slots[i].vrest_of_objects[j] as i8) > 0 {
                pool.slots[i].vrest_of_objects[j] -= 1;
            }
            if (pool.slots[j].vrest_of_objects[i] as i8) > 0 {
                pool.slots[j].vrest_of_objects[i] -= 1;
            }
        }
    }

    // Active-slot X-sweep broadphase returning canonically ordered overlapping pairs
    let mut pairs = Vec::with_capacity(32);
    sweep_broadphase_pairs(pool, db, &mut pairs);
    for (att, inj) in pairs {
        does_attack_success(pool, db, rng, att, inj, mode);
    }

    world_process_firzen_fusion(pool, db, 0);
}

/// 1:1 Lift of `0x004196f0`: Averages accumulated combat impulse velocities across active slots.
pub fn world_average_velocities(pool: &mut ObjectPool) {
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        let obj = &mut pool.slots[i];
        if obj.shaking == 0 {
            if obj.attacks != 0 {
                // Multiplies first, as the original does. The other way round, speeds that decide on
                // the next frame end up a hair below the whole number they should be.
                let average = |sum: f64| sum * 2.0 / f64::from(obj.attacks + 1);
                obj.x_velocity = average(obj.pic_x_gain);
                obj.y_velocity = average(obj.y_accl);
                obj.z_velocity = average(obj.z_accl);
                obj.attacks = 0;
            }
            obj.pic_x_gain = 0.0;
            obj.y_accl = 0.0;
            obj.z_accl = 0.0;
        }
    }
}

/// 1:1 Lift of `0x004197a0`: Unpacks 8-slot network/replay input bytes and latches `holding_*`.
pub fn slot_unpack_network_inputs(
    pool: &mut ObjectPool,
    packet_bytes: Option<&[u8; 8]>,
    clear_mode: i32,
) {
    for i in 0..8usize {
        let obj = &mut pool.slots[i];
        obj.latch_holding_from_click();
        if clear_mode == 0 {
            if let Some(bytes) = packet_bytes {
                let inp = InputState::from_packed_byte(bytes[i]);
                obj.click_up = inp.up;
                obj.click_down = inp.down;
                obj.click_left = inp.left;
                obj.click_right = inp.right;
                obj.click_attack = inp.attack;
                obj.click_jump = inp.jump;
                obj.click_defend = inp.defend;
            }
        }
    }
}

/// Speed along x of one object out of several that an `opoint` releases at once (`0x0041BC90`). The
/// spread slows down whoever moves already. Without a speed of its own the object takes the spread as
/// it is, whichever way it faces, so a fan released to the left is not the mirror image of one to the
/// right.
#[inline]
pub fn compute_opoint_spread_vx(base_vx: f64, spread: f64) -> f64 {
    if (base_vx > 0.0 && spread > 0.0) || (base_vx < 0.0 && spread < 0.0) {
        base_vx - spread
    } else {
        base_vx + spread
    }
}
