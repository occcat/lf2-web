//! Weapon attachment, `wpoint` synchronization (`0x00417f80`), Milk/Beer drinking via
//! `ConsumableDrinkSpec`, weapon pickup, drop, and throw.

use crate::object::{ObjectPool, OccupiedSlots};
use lf2_core::{
    Lf2Prng, ObjSlot, FACING_RIGHT, MAX_FRAMES, MAX_OBJECTS, STATE_DRINKING, STATE_FALLING,
    STATE_PICKED_CAUGHT, TYPE_CHARACTER, TYPE_DRINK, TYPE_HEAVY_WEAPON, TYPE_LIGHT_WEAPON,
    TYPE_THROW_WEAPON,
};
use lf2_data::{AssetDb, WeaponPickupMode};

/// The frame that attack leads to for somebody with a bottle in their hand.
const DRINKING: u32 = 55;

/// 1:1 Lift of `0x00417f80` (`world_process_weapons`): syncs character `z` and processes all held weapons.
pub fn world_process_weapons(pool: &mut ObjectPool, db: &AssetDb, rng: &mut Lf2Prng) {
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        if let Some(f) = db.file(pool.slots[i].file_idx) {
            if f.obj_type == TYPE_CHARACTER {
                pool.slots[i].z = pool.slots[i].z_position as i32;
            }
        }
    }
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        wpoint_sync_single(pool, db, rng, ObjSlot(i as u16));
    }
}

pub fn wpoint_sync_single(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    weapon_slot: ObjSlot,
) {
    let wid = weapon_slot.as_usize();
    if wid >= MAX_OBJECTS || !pool.exists[wid] {
        return;
    }
    if pool.slots[wid].weapon_type >= 0 || db.file(pool.slots[wid].file_idx).is_none() {
        return;
    }

    let holder_id = pool.slots[wid].holder_id;
    if holder_id < 0
        || (holder_id as usize) >= MAX_OBJECTS
        || !pool.exists[holder_id as usize]
        || db.file(pool.slots[holder_id as usize].file_idx).is_none()
        || pool.slots[holder_id as usize].weapon_id != wid as i32
    {
        pool.slots[wid].weapon_type = 0;
        return;
    }
    let hid = holder_id as usize;
    if wid == hid {
        pool.slots[wid].weapon_type = 0;
        return;
    }

    let weapon_file_idx = pool.slots[wid].file_idx;
    let holder_file_idx = pool.slots[hid].file_idx;
    let Some(w_file) = db.file(weapon_file_idx) else {
        return;
    };
    let Some(h_file) = db.file(holder_file_idx) else {
        return;
    };
    let w_traits = db.traits(weapon_file_idx);
    // There is nothing to drink in NTSD. Its fighters have no frame for it, and some have a move of their
    // own at that number.
    let drink = w_traits.and_then(|t| t.consumable_drink);
    let no_frame_for_it = drink.is_some()
        && w_file.guest != h_file.guest
        && (h_file.frames.get(DRINKING as usize)).is_none_or(|f| f.state != STATE_DRINKING);
    let holder = &mut pool.slots[hid];
    if no_frame_for_it && holder.frame_id1 == DRINKING && holder.frame_id2 != DRINKING {
        // The key has just been pressed.
        holder.drink_without_frame();
    }
    holder.go_on_drinking();

    let holder_f1_id = pool.slots[hid].frame_id1 as usize;
    if holder_f1_id >= MAX_FRAMES {
        return;
    }
    let holder_frame = h_file.frames.get(holder_f1_id);
    let h_state = holder_frame.map(|f| f.state).unwrap_or(0);
    let h_state = pool.slots[hid].state_in(holder_f1_id as u32, h_state);
    let h_centerx = holder_frame.map(|f| f.centerx).unwrap_or(0);
    let h_centery = holder_frame.map(|f| f.centery).unwrap_or(0);
    let wp = holder_frame.map(|f| f.wpoint.clone()).unwrap_or_default();

    let (weapon, holder) = pool.pair_mut(weapon_slot, ObjSlot(hid as u16)).unwrap();

    // 1. ConsumableDrink (Milk / Beer) in STATE_DRINKING (17)
    if h_state == STATE_DRINKING {
        if let Some(drink) = drink {
            if weapon.hp > 0 {
                weapon.hp -= drink.tick_cost;
                if drink.hp_period > 0 && weapon.hp % (drink.hp_period as i32) == 0 {
                    holder.dark_hp = (holder.dark_hp + drink.dark_hp_step).min(holder.max_hp);
                    holder.hp = (holder.hp + drink.hp_step).min(holder.dark_hp);
                }
                if drink.mp_period > 0 && weapon.hp % (drink.mp_period as i32) == 0 {
                    holder.mp = (holder.mp + drink.mp_step).min(500);
                }
                if let Some(cap) = drink.clone_mp_cap {
                    if weapon.clone > -1 && weapon.mp > cap {
                        holder.mp = cap;
                    }
                }
                if weapon.hp < 1 {
                    let seed = if drink.tick_cost == 1 { 0x88 } else { 0x89 };
                    holder.weapon_type = 0;
                    weapon.weapon_type = 0;
                    holder.weapon_id = 0;
                    weapon.holder_id = 0;
                    weapon.frame_id1 = 0;
                    weapon.y_velocity = -8.0;
                    weapon.x_velocity = f64::from(rng.next(seed, 7) - 3);
                    holder.frame_id1 = 0;
                    if no_frame_for_it {
                        holder.wait_counter = 0;
                    }
                    weapon.weapon_hp = 0;
                    return;
                }
            }
        }
    }

    // 2. Authentic wpoint sync (0x00417f80)
    weapon.facing = holder.facing;
    weapon.shaking = holder.shaking;

    if wp.kind == 1 {
        if (wp.weaponact as usize) >= MAX_FRAMES {
            // NTSD sentinel weaponact (e.g. 1000 / 9998 on Chakra Charge end) -> detach & despawn
            holder.weapon_type = 0;
            holder.weapon_id = 0;
            weapon.weapon_type = 0;
            weapon.holder_id = 0;
            pool.exists[wid] = false;
            return;
        }
        weapon.frame_id1 = wp.weaponact;

        let world_wx = if holder.facing == FACING_RIGHT {
            holder.x - h_centerx + wp.x
        } else {
            holder.x + h_centerx - wp.x
        };
        let world_wy = holder.y - h_centery + wp.y;

        // Unconditional 0x00417f80 alignment (supports NTSD Held-Rasengan & 14 self-catch jutsus)
        let (w_cx, w_cy, w_wpx, w_wpy) = w_file
            .frames
            .get(weapon.frame_id1 as usize)
            .map(|wf| (wf.centerx, wf.centery, wf.wpoint.x, wf.wpoint.y))
            .unwrap_or((0, 0, 0, 0));

        weapon.x = if weapon.facing == FACING_RIGHT {
            (w_cx - w_wpx) + world_wx
        } else {
            (w_wpx - w_cx) + world_wx
        };
        weapon.y = (w_cy - w_wpy) + world_wy;

        weapon.z = holder.z;
        if wp.cover == 0 {
            weapon.z += 1;
            weapon.y -= 1;
        } else {
            weapon.z -= 1;
            weapon.y += 1;
        }

        weapon.z_position = f64::from(weapon.z);
        weapon.x_position = f64::from(weapon.x);
        weapon.y_position = f64::from(weapon.y);
    } else if wp.kind == 0 {
        weapon.x = holder.x;
        weapon.y = holder.y - 40;
        weapon.z = holder.z;
        weapon.x_position = f64::from(weapon.x);
        weapon.y_position = f64::from(weapon.y);
        weapon.z_position = f64::from(weapon.z);
    }

    // 3. Drop weapon when holder is falling (STATE_FALLING = 12) or caught (STATE_PICKED_CAUGHT = 10)
    if h_state == STATE_FALLING || h_state == STATE_PICKED_CAUGHT {
        holder.weapon_type = 0;
        weapon.weapon_type = 0;
        let rf = rng.next(0x8a, 16) as u32;
        weapon.frame_id1 = if w_file.frames.is_present(rf as i32) {
            rf
        } else {
            0
        };
        if holder.attacks == 1 {
            weapon.y_velocity = holder.y_accl;
            weapon.x_velocity = holder.pic_x_gain / 3.0;
        } else {
            weapon.y_velocity = holder.y_velocity;
            weapon.x_velocity = holder.x_velocity / 3.0;
        }
        if -2.0 < weapon.y_position {
            weapon.y_position = -2.0;
        }
    }

    // 4. Weapon throw impulse when wpoint.dvx != 0
    if wp.dvx != 0 {
        let wtype = w_file.obj_type;
        if matches!(wtype, TYPE_LIGHT_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK) {
            weapon.thrower_slot = Some(ObjSlot(hid as u16));
            weapon.frame_id1 = 40;
            weapon.x_velocity = if holder.facing == FACING_RIGHT {
                f64::from(wp.dvx)
            } else {
                f64::from(-wp.dvx)
            };
            weapon.y_velocity = f64::from(wp.dvy);
            holder.weapon_type = 0;
            weapon.weapon_type = 0;
            if holder.click_up && !holder.click_down {
                weapon.z_velocity = f64::from(-wp.dvz);
            } else if !holder.click_up && holder.click_down {
                weapon.z_velocity = f64::from(wp.dvz);
            }
        }
        if wtype == TYPE_HEAVY_WEAPON {
            weapon.frame_id1 = rng.next(0x8b, 6) as u32;
            weapon.x_velocity = if holder.facing == FACING_RIGHT {
                f64::from(wp.dvx)
            } else {
                f64::from(-wp.dvx)
            };
            weapon.y_velocity = f64::from(wp.dvy);
            holder.weapon_type = 0;
            weapon.weapon_type = 0;
            if holder.click_up && !holder.click_down {
                weapon.z_velocity = f64::from(-wp.dvz);
            } else if !holder.click_up && holder.click_down {
                weapon.z_velocity = f64::from(wp.dvz);
            }
        }
    }

    // 5. Explicit weapon drop (wpoint.kind == 3)
    if wp.kind == 3 {
        weapon.weapon_type = 0;
        holder.weapon_type = 0;
        let rf3 = rng.next(0x8c, 6) as u32;
        weapon.frame_id1 = if w_file.frames.is_present(rf3 as i32) {
            rf3
        } else {
            0
        };
        weapon.x_velocity = f64::from(rng.next(0x8d, 7) - 3);
        weapon.y_velocity = f64::from(-rng.next(0x8e, 4));
        weapon.z_velocity = f64::from(rng.next(0x8f, 5) - 2) / 5.0;
    }
}

/// Validates that all holders' `weapon_id` references still point to live weapons held by them.
pub fn world_validate_weapon_holders(pool: &mut ObjectPool) {
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        if pool.slots[i].weapon_type <= 0 {
            continue;
        }
        let wid = pool.slots[i].weapon_id;
        let valid = wid >= 0
            && (wid as usize) < MAX_OBJECTS
            && pool.exists[wid as usize]
            && pool.slots[wid as usize].holder_id == i as i32;
        if !valid {
            pool.slots[i].weapon_type = 0;
        }
    }
}

/// Picks up a nearby grounded weapon into `char_slot`.
pub fn try_pickup_weapon(pool: &mut ObjectPool, db: &AssetDb, char_slot: ObjSlot) -> bool {
    let cid = char_slot.as_usize();
    if cid >= MAX_OBJECTS || !pool.exists[cid] {
        return false;
    }
    let (cx, cy, cz, c_team) = {
        let c = &pool.slots[cid];
        if db.file(c.file_idx).is_none() || c.hp <= 0 || c.weapon_type != 0 || c.fall > 0 {
            return false;
        }
        (c.x, c.y, c.z, c.team)
    };

    for wid in 0..MAX_OBJECTS {
        if wid == cid || !pool.exists[wid] {
            continue;
        }
        let w = &pool.slots[wid];
        if w.holder_id != 0 || w.weapon_type < 0 {
            continue;
        }
        let Some(wf) = db.file(w.file_idx) else {
            continue;
        };
        if !matches!(
            wf.obj_type,
            TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
        ) {
            continue;
        }
        if (cx - w.x).abs() <= 35 && (cy - w.y).abs() <= 30 && (cz - w.z).abs() <= 15 {
            let pickup_mode = db
                .traits(w.file_idx)
                .map(|t| t.weapon_physics.pickup_mode)
                .unwrap_or_default();
            let obj_type = wf.obj_type;
            let (character, weapon) = pool.pair_mut(char_slot, ObjSlot(wid as u16)).unwrap();

            match obj_type {
                TYPE_LIGHT_WEAPON => {
                    character.weapon_type = if pickup_mode == WeaponPickupMode::ThrowableLight101 {
                        101
                    } else {
                        1
                    };
                    character.frame_id1 = 115;
                }
                TYPE_THROW_WEAPON => {
                    character.weapon_type = 4;
                    character.frame_id1 = 115;
                }
                TYPE_DRINK => {
                    if weapon.hp < 1 {
                        character.weapon_type = 4;
                        weapon.weapon_hp = 0;
                    } else {
                        character.weapon_type = 6;
                    }
                    character.frame_id1 = 115;
                }
                _ => {
                    character.weapon_type = 2;
                    character.frame_id1 = 116;
                }
            }

            weapon.weapon_type = -character.weapon_type;
            character.weapon_id = wid as i32;
            weapon.holder_id = cid as i32;
            weapon.owner = cid as i32;
            weapon.team = c_team;
            character.wait_counter = 0;
            character.get_weapon_counter += 1;
            return true;
        }
    }
    false
}

/// Drops the weapon currently held by `char_slot`.
pub fn drop_weapon(pool: &mut ObjectPool, rng: &mut Lf2Prng, char_slot: ObjSlot) {
    let cid = char_slot.as_usize();
    if cid >= MAX_OBJECTS || !pool.exists[cid] {
        return;
    }
    let wid = pool.slots[cid].weapon_id;
    if wid >= 0 && (wid as usize) < MAX_OBJECTS && pool.exists[wid as usize] {
        let w = &mut pool.slots[wid as usize];
        w.weapon_type = 0;
        w.frame_id1 = rng.next(0x8c, 6) as u32;
        w.x_velocity = f64::from(rng.next(0x8d, 7) - 3);
        w.y_velocity = f64::from(-rng.next(0x8e, 4));
        w.z_velocity = f64::from(rng.next(0x8f, 5) - 2) / 5.0;
        if -2.0 < w.y_position {
            w.y_position = -2.0;
        }
    }
    pool.slots[cid].weapon_type = 0;
}

/// Throws the weapon currently held by `char_slot`.
pub fn throw_weapon(pool: &mut ObjectPool, db: &AssetDb, rng: &mut Lf2Prng, char_slot: ObjSlot) {
    let cid = char_slot.as_usize();
    if cid >= MAX_OBJECTS || !pool.exists[cid] || pool.slots[cid].weapon_type <= 0 {
        return;
    }
    let wid = pool.slots[cid].weapon_id;
    if wid < 0 || (wid as usize) >= MAX_OBJECTS || !pool.exists[wid as usize] || wid as usize == cid
    {
        pool.slots[cid].weapon_type = 0;
        return;
    }
    let Some(c_file) = db.file(pool.slots[cid].file_idx) else {
        pool.slots[cid].weapon_type = 0;
        return;
    };
    let Some(w_file) = db.file(pool.slots[wid as usize].file_idx) else {
        pool.slots[cid].weapon_type = 0;
        return;
    };
    let wtype = w_file.obj_type;
    let cf_id = if (pool.slots[cid].frame_id1 as usize) < MAX_FRAMES {
        pool.slots[cid].frame_id1 as usize
    } else {
        0
    };
    let wp = c_file
        .frames
        .get(cf_id)
        .map(|f| f.wpoint.clone())
        .unwrap_or_default();

    let tvx = if wp.dvx != 0 { f64::from(wp.dvx) } else { 12.0 };
    let tvy = if wp.dvy != 0 { f64::from(wp.dvy) } else { -3.0 };
    let tvz = f64::from(wp.dvz);

    let (character, weapon) = pool.pair_mut(char_slot, ObjSlot(wid as u16)).unwrap();
    if matches!(wtype, TYPE_LIGHT_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK) {
        weapon.thrower_slot = Some(char_slot);
        weapon.frame_id1 = 40;
    } else {
        weapon.frame_id1 = rng.next(0x8b, 6) as u32;
    }
    weapon.x_velocity = if character.facing == FACING_RIGHT {
        tvx
    } else {
        -tvx
    };
    weapon.y_velocity = tvy;
    if character.click_up && !character.click_down {
        weapon.z_velocity = -tvz;
    } else if !character.click_up && character.click_down {
        weapon.z_velocity = tvz;
    }
    character.weapon_type = 0;
    weapon.weapon_type = 0;
}
