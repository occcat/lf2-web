//! Grapple / `cpoint` chaining (`0x00418c30`), synchronization (`0x004187b0`), Rudolf copy
//! transform (`throwinjury == -1`), and Firzen partner fusion (`0x004064d0`).

use crate::events::{NoopObserver, SimObserver};
use crate::object::{ObjectPool, OccupiedSlots};
use crate::pose::Pose;
use lf2_core::{
    ObjSlot, FACING_RIGHT, MAX_FRAMES, MAX_OBJECTS, STATE_CATCHING, STATE_LYING,
    STATE_PICKED_CAUGHT, STATE_RUNNING,
};
use lf2_data::{AssetDb, CPOINT_THROWVX_SENTINEL};

#[inline]
fn is_unset_cpoint_throw(v: i32) -> bool {
    v == 0 || v == CPOINT_THROWVX_SENTINEL || v == -842_150_451
}

#[inline]
fn sanitize_cpoint_param(v: i32) -> i32 {
    if v == CPOINT_THROWVX_SENTINEL || v == -842_150_451 {
        0
    } else {
        v.clamp(-200, 200)
    }
}

/// 1:1 Lift of `0x00418c30` (`world_process_cpoint_chain`).
pub fn world_process_cpoint_chain(pool: &mut ObjectPool, db: &AssetDb) {
    world_process_cpoint_chain_observed(pool, db, &mut NoopObserver);
}

/// Observed variant of `world_process_cpoint_chain` firing `SimObserver::on_frame_enter` (QA hook #4).
pub fn world_process_cpoint_chain_observed<O: SimObserver>(
    pool: &mut ObjectPool,
    db: &AssetDb,
    observer: &mut O,
) {
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        cpoint_chain_single_observed(pool, db, ObjSlot(i as u16), observer);
    }
}

/// 1:1 Lift of `0x004187b0` (`world_process_cpoint_sync`).
pub fn world_process_cpoint_sync(pool: &mut ObjectPool, db: &AssetDb) {
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        cpoint_sync_single(pool, db, ObjSlot(i as u16));
    }
}

pub fn cpoint_sync_single(pool: &mut ObjectPool, db: &AssetDb, catcher_slot: ObjSlot) {
    let cid = catcher_slot.as_usize();
    if cid >= MAX_OBJECTS || !pool.exists[cid] {
        return;
    }
    let catcher_fidx = pool.slots[cid].file_idx;
    let Some(c_file) = db.file(catcher_fidx) else {
        return;
    };
    let cf1_id = pool.slots[cid].frame_id1 as usize;
    let Some(catcher_frame) = c_file.frames.get(cf1_id) else {
        return;
    };
    let cp = &catcher_frame.cpoint;

    // Projectiles are no exception: nothing leads to the frame NTSD's rasenshuriken (229) catches on.
    if cp.kind != 1 || catcher_frame.state != STATE_CATCHING {
        return;
    }

    let vid_i32 = pool.slots[cid].cpoint_catcher;
    if vid_i32 < 0 || (vid_i32 as usize) >= MAX_OBJECTS || !pool.exists[vid_i32 as usize] {
        return;
    }
    let vid = vid_i32 as usize;
    if vid == cid {
        return;
    }
    let victim_fidx = pool.slots[vid].file_idx;
    let Some(v_file) = db.file(victim_fidx) else {
        return;
    };
    let vf1_id = pool.slots[vid].frame_id1 as usize;
    let Some(v_initial_frame) = v_file.frames.get(vf1_id) else {
        return;
    };
    if pool.slots[vid].cpoint_caught != cid as i32 || v_initial_frame.cpoint.kind != 2 {
        return;
    }

    let owner_slot_idx = {
        let o = pool.slots[cid].owner;
        if o >= 0 && (o as usize) < MAX_OBJECTS {
            o as usize
        } else {
            cid
        }
    };

    let mut credit_kills = 0u32;
    let mut credit_attack = 0u32;
    let pose = Pose::of_held(db, catcher_fidx, victim_fidx, cp.vaction);

    {
        let (catcher, victim) = pool.pair_mut(catcher_slot, ObjSlot(vid as u16)).unwrap();

        if (victim.shaking == 0 && cp.hurtable == 1) || cp.hurtable == 0 {
            if let Some(pose) = pose {
                if cp.vaction < 0 {
                    victim.facing = 1 - victim.facing;
                }
                pose.strike(victim);
            }
        } else if (victim.frame_id1 as i32) < 0 {
            victim.facing = 1 - victim.facing;
            victim.frame_id1 = victim.frame_id1.wrapping_neg();
        }

        let mut dmg = cp.injury();
        if dmg != 0 && catcher.wait_counter == 0 {
            if dmg < 1 {
                victim.hp += dmg;
                victim.dark_hp += dmg / 3;
                catcher.wait_counter = 1;
            } else {
                if victim.armor_multiplier > 0 {
                    dmg = (dmg * 100) / (victim.armor_multiplier as i32);
                }
                if victim.hp > 0 && victim.hp <= dmg && victim.clone == -1 {
                    credit_kills = 1;
                }
                victim.hp -= dmg;
                victim.dark_hp -= dmg / 3;
                catcher.wait_counter = 1;
                catcher.shaking = 2;
                victim.shaking = -3;
                victim.hp_lost = victim.hp_lost.wrapping_add(dmg as u32);
                credit_attack = dmg as u32;
            }
        }

        let world_cx = if catcher.facing == FACING_RIGHT {
            catcher.x - catcher_frame.centerx + cp.x
        } else {
            catcher.x + catcher_frame.centerx - cp.x
        };

        let vact_idx = pose.map_or(victim.frame_id1, |pose| pose.frame) as usize;
        if vact_idx >= MAX_FRAMES || (victim.frame_id1 as usize) >= MAX_FRAMES {
            // Still apply credit below if damage occurred
        } else {
            let (va_cpx, va_cpy) = v_file
                .frames
                .get(vact_idx)
                .map(|f| (f.cpoint.x, f.cpoint.y))
                .unwrap_or((0, 0));
            let (vc_cx, vc_cy) = v_file
                .frames
                .get(victim.frame_id1 as usize)
                .map(|f| (f.centerx, f.centery))
                .unwrap_or((0, 0));

            victim.x = if victim.facing == FACING_RIGHT {
                (vc_cx - va_cpx) + world_cx
            } else {
                (va_cpx - vc_cx) + world_cx
            };

            let world_cy = catcher.y - catcher_frame.centery + cp.y;
            victim.y = (vc_cy - va_cpy) + world_cy;

            victim.z = catcher.z;
            if cp.cover() % 10 == 0 {
                victim.z -= 1;
                victim.y += 1;
            } else {
                victim.z += 1;
                victim.y -= 1;
            }

            let face_mode = cp.cover() / 10;
            if face_mode == 1 {
                victim.facing = catcher.facing;
            } else if face_mode == 2 {
                victim.facing = 1 - catcher.facing;
            }

            // Their speed is left alone, and is theirs again when they are let go.
            victim.z_position = f64::from(victim.z);
            victim.x_position = f64::from(victim.x);
            victim.y_position = f64::from(victim.y);
        }
    }

    if credit_kills > 0 {
        pool.slots[owner_slot_idx].kills =
            pool.slots[owner_slot_idx].kills.wrapping_add(credit_kills);
    }
    if credit_attack > 0 {
        pool.slots[owner_slot_idx].total_attack = pool.slots[owner_slot_idx]
            .total_attack
            .wrapping_add(credit_attack);
    }
}

pub fn cpoint_chain_single(pool: &mut ObjectPool, db: &AssetDb, obj_slot: ObjSlot) {
    cpoint_chain_single_observed(pool, db, obj_slot, &mut NoopObserver);
}

pub fn cpoint_chain_single_observed<O: SimObserver>(
    pool: &mut ObjectPool,
    db: &AssetDb,
    obj_slot: ObjSlot,
    observer: &mut O,
) {
    let oid = obj_slot.as_usize();
    if oid >= MAX_OBJECTS || !pool.exists[oid] {
        return;
    }
    let obj_fidx = pool.slots[oid].file_idx;
    let Some(obj_file) = db.file(obj_fidx) else {
        return;
    };
    let f4_id = pool.slots[oid].frame_id4 as usize;
    let f1_id = pool.slots[oid].frame_id1 as usize;
    if f4_id >= MAX_FRAMES || f1_id >= MAX_FRAMES {
        return;
    }

    let cp = obj_file
        .frames
        .get(f4_id)
        .map(|f| f.cpoint.clone())
        .unwrap_or_default();

    if cp.kind == 1 && pool.slots[oid].shaking >= 0 {
        // A throw frame throws the victim it is linked to even when the hold itself is over, as when a
        // third fighter knocks the victim away on that very tick.
        let throws = !is_unset_cpoint_throw(cp.throwvx);
        let vid_i32 = pool.slots[oid].cpoint_catcher;
        let valid_pair = if vid_i32 >= 0
            && (vid_i32 as usize) < MAX_OBJECTS
            && (vid_i32 as usize) != oid
            && pool.exists[vid_i32 as usize]
        {
            let v = &pool.slots[vid_i32 as usize];
            v.cpoint_caught == oid as i32
                && db
                    .file(v.file_idx)
                    .and_then(|vf| vf.frames.get(v.frame_id4 as usize))
                    .map(|f| f.cpoint.kind == 2)
                    .unwrap_or(false)
        } else {
            false
        };

        if valid_pair {
            let vid = vid_i32 as usize;
            let mut broke_out = false;
            {
                let (obj, victim) = pool.pair_mut(obj_slot, ObjSlot(vid as u16)).unwrap();
                if cp.decrease > 0 {
                    obj.cpoint_hold_timer -= cp.decrease;
                }
                if cp.decrease < 0 {
                    obj.cpoint_hold_timer += cp.decrease;
                    if obj.cpoint_hold_timer < 0 {
                        obj.frame_id1 = 0;
                        obj.attacks = 1;
                        victim.attacks = 1;
                        victim.pic_x_gain = if victim.x < obj.x { -4.0 } else { 4.0 };
                        victim.y_accl = -3.0;
                        victim.frame_id1 = 181;
                        if !throws {
                            victim.cpoint_caught = -1;
                            obj.cpoint_catcher = -1;
                        }
                        broke_out = true;
                    }
                }

                if !broke_out {
                    let mut apply_chain =
                        |obj: &mut crate::object::Object,
                         victim: &mut crate::object::Object,
                         next_act: i32| {
                            let mut nf = next_act;
                            if nf < 0 {
                                obj.facing = 1 - obj.facing;
                                nf = -nf;
                            }
                            obj.frame_id1 = nf as u32;
                            if let Some(next_fr) = obj_file.frames.get(obj.frame_id1 as usize) {
                                observer.on_frame_enter(obj_slot, obj.frame_id1);
                                let next_vact = next_fr.cpoint.vaction;
                                if next_vact > 0 && (next_vact as usize) < MAX_FRAMES {
                                    let pose =
                                        Pose::of_held(db, obj_fidx, victim.file_idx, next_vact);
                                    if let Some(pose) = pose {
                                        pose.strike(victim);
                                    }
                                }
                            }
                            victim.wait_counter = 0;
                            obj.wait_counter = 0;
                        };

                    if obj.click_attack
                        && obj.attack_press > 0
                        && cp.aaction != 0
                        && ((!obj.click_left && !obj.click_right) || cp.taction == 0)
                    {
                        apply_chain(obj, victim, cp.aaction);
                    }
                    if obj.click_attack
                        && obj.attack_press > 0
                        && (obj.click_left || obj.click_right || obj.click_up || obj.click_down)
                        && cp.taction != 0
                    {
                        apply_chain(obj, victim, cp.taction);
                    }
                    if obj.click_jump && obj.jump_press > 0 && cp.jaction != 0 {
                        apply_chain(obj, victim, cp.jaction);
                    }
                }
            }
        } else {
            // 0x00418C30 sends every catcher whose pair is gone back to frame 0, whatever its type.
            // Projectiles rely on it to end a grab: NTSD's Tsukuyomi crow 220 clears its props from there.
            pool.slots[oid].frame_id1 = 0;
            let vid = pool.slots[oid].cpoint_catcher;
            let linked = vid >= 0
                && (vid as usize) < MAX_OBJECTS
                && pool.exists[vid as usize]
                && pool.slots[vid as usize].cpoint_caught == oid as i32;
            if !(throws && linked) {
                pool.slots[oid].cpoint_catcher = -1;
            }
        }

        // Authentic 0x00418C30 guard: ONLY throw when throwvx is explicitly set
        let vid_throw = pool.slots[oid].cpoint_catcher;
        if throws
            && vid_throw >= 0
            && (vid_throw as usize) < MAX_OBJECTS
            && (vid_throw as usize) != oid
            && pool.exists[vid_throw as usize]
        {
            let vid = vid_throw as usize;
            let clean_vx = sanitize_cpoint_param(cp.throwvx);
            let clean_vy = sanitize_cpoint_param(cp.throwvy);
            let clean_vz = sanitize_cpoint_param(cp.throwvz);
            let clean_inj =
                if cp.throwinjury == CPOINT_THROWVX_SENTINEL || cp.throwinjury == -842_150_451 {
                    0
                } else {
                    cp.throwinjury
                };

            let mut rudolf_copied_file_idx = None;
            {
                let victim_fidx = pool.slots[vid].file_idx;
                let victim_file_id = db.file(victim_fidx).map(|f| f.id as i32);
                let (obj, victim) = pool.pair_mut(obj_slot, ObjSlot(vid as u16)).unwrap();

                if clean_inj < 1 {
                    if clean_inj == -1 {
                        if let Some(vfid) = victim_file_id {
                            obj.uid = obj_file.id as i32;
                            obj.transformed_to_id = vfid;
                            obj.file_idx = victim_fidx;
                            obj.frame_id1 = 0;
                            rudolf_copied_file_idx = Some(victim_fidx);
                        }
                    }
                } else {
                    victim.thrown_injury = clean_inj;
                }

                // Use obj's current file_idx (which may have just changed on Rudolf copy!)
                if let Some(cur_file) = db.file(obj.file_idx) {
                    if let Some(f1) = cur_file.frames.get_or_blank(obj.frame_id1 as usize) {
                        victim.y = (obj.y - f1.centery) + cp.y;
                        victim.y_position = f64::from(victim.y);
                        victim.x = if obj.facing == FACING_RIGHT {
                            (obj.x - f1.centerx) + cp.x
                        } else {
                            (f1.centerx - cp.x) + obj.x
                        };
                        victim.x_position = f64::from(victim.x);
                        obj.frame_id1 = f1.next as u32;
                        obj.frame_id4 = obj.frame_id1;
                    }
                }
                obj.wait_counter = 0;

                victim.x_velocity = if obj.facing == FACING_RIGHT {
                    f64::from(clean_vx)
                } else {
                    f64::from(-clean_vx)
                };
                let thrown = if cp.vaction > 0 && (cp.vaction as usize) < MAX_FRAMES {
                    Pose::of_held(db, obj_fidx, victim_fidx, cp.vaction)
                } else {
                    None
                };
                match thrown {
                    Some(pose) => pose.strike(victim),
                    None => victim.frame_id1 = 180,
                }
                victim.frame_id4 = victim.frame_id1;
                victim.y_velocity = f64::from(clean_vy);

                if obj.click_up && !obj.click_down {
                    victim.z_velocity = f64::from(-clean_vz);
                } else if !obj.click_up && obj.click_down {
                    victim.z_velocity = f64::from(clean_vz);
                }
                victim.cpoint_caught = -1;
                obj.cpoint_catcher = -1;
            }

            // Rudolf clone sweep
            if let Some(new_fidx) = rudolf_copied_file_idx {
                for k in 0..MAX_OBJECTS {
                    if pool.exists[k] && pool.slots[k].clone == oid as i32 {
                        pool.slots[k].file_idx = new_fidx;
                    }
                }
            }
        }

        let obj = &mut pool.slots[oid];
        if cp.dircontrol == 1 && obj.wait_counter == 2 {
            if obj.click_right && !obj.click_left {
                obj.facing = FACING_RIGHT;
            }
            if !obj.click_right && obj.click_left {
                obj.facing = 1;
            }
        }
        if cp.dircontrol == -1 && obj.wait_counter == 2 {
            if obj.click_right && !obj.click_left {
                obj.facing = 1;
            }
            if !obj.click_right && obj.click_left {
                obj.facing = FACING_RIGHT;
            }
        }
    } else {
        let is_victim = obj_file
            .frames
            .get(f1_id)
            .map(|f| f.cpoint.kind == 2 || f.state == STATE_PICKED_CAUGHT)
            .unwrap_or(false);
        if is_victim {
            let c_id = pool.slots[oid].cpoint_caught;
            let catcher_valid =
                if c_id >= 0 && (c_id as usize) < MAX_OBJECTS && pool.exists[c_id as usize] {
                    let catcher = &pool.slots[c_id as usize];
                    catcher.cpoint_catcher == oid as i32
                        && db
                            .file(catcher.file_idx)
                            .and_then(|cf| cf.frames.get(catcher.frame_id1 as usize))
                            .map(|f| f.cpoint.kind == 1)
                            .unwrap_or(false)
                } else {
                    false
                };

            if !catcher_valid {
                let obj = &mut pool.slots[oid];
                obj.cpoint_caught = -1;
                obj.frame_id1 = 212;
                obj.wait_counter = 0;
                obj.y_velocity = -3.0;
                // `y` follows with the next movement, which a hit pause puts off.
                if obj.y_position > -2.0 {
                    obj.y_position = -2.0;
                }
            }
        }
    }
}

/// 1:1 Lift of `0x004064d0` (`world_process_firzen_fusion`) driven by `EditionRuleset::firzen_fusion`.
///
/// - Vanilla: Firen(7) + Freeze(8) -> Firzen(51)
/// - Kate1..3: Firen(3) + Freeze(8) -> Firzen(55)
/// - NTSD: disabled (`None`)
///
/// Both partners have to come from the same edition, whose rules they go by, and so does whoever
/// they become.
pub fn world_process_firzen_fusion(pool: &mut ObjectPool, db: &AssetDb, unlock_chars: i32) {
    let mut rulesets = std::iter::once(&db.ruleset).chain(&db.guests);
    if rulesets.all(|rules| rules.firzen_fusion.is_none()) {
        return;
    }

    for i in 0..20usize {
        if pool.slots[i].firen_counter > 0 {
            pool.slots[i].firen_counter -= 1;
        }
        if !pool.exists[i] {
            continue;
        }
        let fidx = pool.slots[i].file_idx;
        let Some(file_i) = db.file(fidx) else {
            continue;
        };
        let Some((firen_id, freeze_id, firzen_id)) = db.home_ruleset(fidx).firzen_fusion else {
            continue;
        };
        let fid = file_i.original_id;
        let want_partner_id = if fid == firen_id {
            Some(freeze_id)
        } else if fid == freeze_id {
            Some(firen_id)
        } else {
            None
        };

        if let Some(want_pid) = want_partner_id {
            let i_state = file_i
                .frames
                .get(pool.slots[i].frame_id1 as usize)
                .map(|f| f.state)
                .unwrap_or(u32::MAX);
            if pool.slots[i].hp > 0
                && i_state == STATE_RUNNING
                && pool.slots[i].firen_counter == 0
                && (pool.slots[i].hp < 177 || unlock_chars == 1)
            {
                let mut found_partner = None;
                for j in 0..20usize {
                    if j == i || !pool.exists[j] {
                        continue;
                    }
                    let p = &pool.slots[j];
                    let Some(pf) = db.file(p.file_idx) else {
                        continue;
                    };
                    if pf.original_id != want_pid
                        || pf.guest != file_i.guest
                        || p.hp <= 0
                        || pool.slots[i].team != p.team
                        || p.firen_counter != 0
                        || (p.hp >= 177 && unlock_chars != 1)
                    {
                        continue;
                    }
                    let Some(p_state) = pf
                        .frames
                        .get_or_blank(p.frame_id1 as usize)
                        .map(|f| f.state)
                    else {
                        continue;
                    };
                    if p_state == STATE_RUNNING || (p_state != STATE_LYING && p.y == 0 && j > 9) {
                        let dx = (pool.slots[i].x - p.x).abs();
                        let dz = (pool.slots[i].z - p.z).abs();
                        if dx < 50 && dz < 8 && (p.x <= pool.slots[i].x || j > 9) && i < 10 {
                            found_partner = Some(j);
                            break;
                        }
                    }
                }

                if let Some(j) = found_partner {
                    if let Some(firzen_fidx) = db.resolve_ref(fidx, firzen_id) {
                        let p_fid = db.file(pool.slots[j].file_idx).map(|f| f.id).unwrap_or(0);
                        let (obj, partner) = pool.pair_mut_raw(i, j).unwrap();
                        obj.hp += partner.hp;
                        obj.dark_hp += partner.dark_hp;
                        if obj.dark_hp > obj.max_hp {
                            obj.dark_hp = obj.max_hp;
                        }
                        if obj.hp > obj.dark_hp {
                            obj.hp = obj.dark_hp;
                        }
                        obj.frame_id1 = 290;
                        obj.fusion_state = 1;
                        obj.x_velocity = 0.0;
                        partner.y_velocity = 0.0;
                        obj.x = (partner.x + obj.x) / 2;
                        obj.z = (partner.z + obj.z) / 2;
                        obj.x_position = f64::from(obj.x);
                        obj.z_position = f64::from(obj.z);
                        obj.fusion_partner = Some(ObjSlot(j as u16));
                        obj.firen_counter = 4500;
                        obj.fusion_self_id = file_i.id as i32;
                        obj.fusion_partner_id = p_fid as i32;
                        obj.file_idx = firzen_fidx;
                        obj.mp = 500;
                        pool.exists[j] = false;
                    }
                }
            }
        } else if fid == firzen_id
            && pool.slots[i].fusion_state == 1
            && (pool.slots[i].frame_id1 < 9 || pool.slots[i].frame_id1 > 260)
            && pool.slots[i].firen_counter < 1
        {
            let p_slot = pool.slots[i].fusion_partner;
            let self_id = pool.slots[i].fusion_self_id as u32;
            let partner_id = pool.slots[i].fusion_partner_id as u32;
            pool.slots[i].fusion_state = -1;
            pool.slots[i].firen_counter = 900;

            if let Some(self_fidx) = db.file_idx_by_id(self_id) {
                pool.slots[i].file_idx = self_fidx;
            }
            if let Some(ps) = p_slot {
                let p_idx = ps.as_usize();
                if p_idx < MAX_OBJECTS && p_idx != i {
                    if let Some((p_fidx, p_file)) = db.file_by_id(partner_id) {
                        // `owner` tells where its score counts, which stays the same.
                        let owner = pool.slots[p_idx].owner;
                        pool.slots[p_idx].reset_newborn();
                        pool.slots[p_idx].owner = owner;
                        pool.slots[p_idx].file_idx = p_fidx;
                        pool.slots[p_idx].weapon_hp = p_file.weapon_hp;
                        pool.exists[p_idx] = true;
                    }
                    let (obj, partner) = pool.pair_mut_raw(i, p_idx).unwrap();
                    // Half of more than 1000 would be more than a newborn can have.
                    partner.max_hp = partner.max_hp.max(obj.max_hp);
                    partner.hp = obj.hp / 2;
                    partner.dark_hp = obj.dark_hp / 2;
                    obj.hp /= 2;
                    obj.dark_hp /= 2;
                    partner.x = obj.x;
                    partner.z = obj.z;
                    partner.y = 0;
                    partner.x_position = f64::from(partner.x);
                    partner.z_position = f64::from(partner.z);
                    partner.y_position = 0.0;
                    obj.x_velocity = 0.0;
                    partner.x_velocity = 0.0;
                    partner.facing = 1 - obj.facing;
                    obj.frame_id1 = 112;
                    partner.frame_id1 = 112;
                    obj.mp = 0;
                    partner.mp = 0;
                    partner.team = obj.team;
                }
            }
        }
    }
}

pub fn initiate_grapple(
    pool: &mut ObjectPool,
    db: &AssetDb,
    catcher_slot: ObjSlot,
    victim_slot: ObjSlot,
) -> bool {
    let Some((catcher, victim)) = pool.pair_mut(catcher_slot, victim_slot) else {
        return false;
    };
    let (Some(c_file), Some(_)) = (db.file(catcher.file_idx), db.file(victim.file_idx)) else {
        return false;
    };
    if victim.is_invincible() {
        return false;
    }
    catcher.cpoint_catcher = victim_slot.0 as i32;
    victim.cpoint_caught = catcher_slot.0 as i32;
    catcher.cpoint_hold_timer = 300;
    catcher.wait_counter = 0;
    victim.fall = 0;
    victim.wait_counter = 0;
    victim.x_velocity = 0.0;
    victim.y_velocity = 0.0;
    victim.z_velocity = 0.0;
    let vact = c_file
        .frames
        .get(catcher.frame_id1 as usize)
        .map(|f| f.cpoint.vaction)
        .unwrap_or(0);
    victim.frame_id1 = if vact > 0 { vact as u32 } else { 230 };
    victim.frame_id4 = victim.frame_id1;
    true
}

pub fn release_grapple(pool: &mut ObjectPool, catcher_slot: ObjSlot) {
    let cid = catcher_slot.as_usize();
    if cid >= MAX_OBJECTS || !pool.exists[cid] {
        return;
    }
    let vid = pool.slots[cid].cpoint_catcher;
    if vid >= 0 && (vid as usize) < MAX_OBJECTS && pool.exists[vid as usize] {
        let v = &mut pool.slots[vid as usize];
        v.cpoint_caught = -1;
        v.frame_id1 = 212;
        v.y_velocity = -3.0;
        if v.y_position > -2.0 {
            v.y_position = -2.0;
        }
        v.wait_counter = 0;
    }
    pool.slots[cid].cpoint_catcher = -1;
}
