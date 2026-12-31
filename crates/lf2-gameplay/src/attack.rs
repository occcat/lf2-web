//! Combat hit detection (`0x00417400`), damage/armor/elemental/special ITR resolution
//! (`0x0042e100`) using `ObjectPool::pair_mut` + stack-backed `CombatEffectBuf`, and
//! `spawn_projectile`.

use crate::broadphase::sweep_broadphase_pairs;
use crate::events::{AudioEvent, HitSpark};
use crate::hidden_body;
use crate::object::{Object, ObjectPool, OccupiedSlots};
use crate::pose::{Pose, FIRE, ICE};
use lf2_core::{
    clamp_spark_coord, is_itr_bdy_overlap, FileIdx, Lf2Prng, ObjSlot, VisualRng, BAT_CHASE_DAT,
    CRIMINAL_DAT, EFFECT_BLEED, EFFECT_FIRE, EFFECT_FIRE_EXPLODE, EFFECT_FIRE_EXPLODE_ALT,
    EFFECT_FIRE_JULIAN, EFFECT_FIRE_NO_SOUND, EFFECT_FREEZE, EFFECT_ICE, EFFECT_PUNCH,
    EFFECT_SHINING, FACING_LEFT, FACING_RIGHT, FREEZE_BALL_DAT, FREEZE_COLUMN_DAT, ITR_CATCH,
    ITR_CATCH_INJURED, ITR_FLOAT, ITR_FLUTE, ITR_FORCEFIELD, ITR_FREEZE, ITR_HEAL,
    ITR_NORMAL_ATTACK, ITR_PICK_UP_WEAPON, ITR_ROWING_PICK, ITR_SUPER_PUNCH, ITR_THROWN,
    ITR_WEAPON_STRENGTH, ITR_WHIRLWIND_ICE, ITR_WHIRLWIND_WIND, MAX_FRAMES, MAX_OBJECTS,
    STATE_BURNING, STATE_DEFEND, STATE_DIZZY, STATE_FALLING, STATE_FIRE_RUN, STATE_ICE,
    STATE_INJURED_1, STATE_PICKED_CAUGHT, TYPE_ATTACK, TYPE_CHARACTER, TYPE_CRIMINAL, TYPE_DRINK,
    TYPE_HEAVY_WEAPON, TYPE_LIGHT_WEAPON, TYPE_THROW_WEAPON,
};
use lf2_data::{AssetDb, Itr, WeaponPickupMode};

/// Deferred cross-slot side effect applied immediately after releasing `pair_mut(attacker, injured)`.
#[derive(Copy, Clone, Debug)]
enum CombatEffect {
    CreditKill {
        slot: usize,
    },
    CreditAttack {
        slot: usize,
        dmg: u32,
    },
    SetShaking {
        slot: usize,
        val: i32,
    },
    NegatePositiveShaking {
        slot: usize,
    },
    SetVrest {
        target_slot: usize,
        source_slot: usize,
        val: u8,
    },
    DropHeavyWeapon {
        weapon_slot: usize,
        frame_id1: u32,
        y_vel: f64,
    },
    Despawn {
        slot: usize,
    },
    AddSpark {
        owner_slot: usize,
        spark: HitSpark,
    },
}

/// Zero-dependency stack-backed effect buffer (16 inline slots, spills to `Vec` only if exceeded).
struct CombatEffectBuf {
    inline: [Option<CombatEffect>; 16],
    inline_len: usize,
    spill: Vec<CombatEffect>,
}

impl CombatEffectBuf {
    #[inline]
    fn new() -> Self {
        Self {
            inline: [None; 16],
            inline_len: 0,
            spill: Vec::new(),
        }
    }

    #[inline]
    fn push(&mut self, eff: CombatEffect) {
        if self.inline_len < self.inline.len() {
            self.inline[self.inline_len] = Some(eff);
            self.inline_len += 1;
        } else {
            self.spill.push(eff);
        }
    }

    fn apply_all(&mut self, pool: &mut ObjectPool) {
        for slot in self.inline[..self.inline_len].iter_mut() {
            if let Some(eff) = slot.take() {
                apply_effect(pool, eff);
            }
        }
        self.inline_len = 0;
        for eff in self.spill.drain(..) {
            apply_effect(pool, eff);
        }
    }
}

#[inline]
fn apply_effect(pool: &mut ObjectPool, eff: CombatEffect) {
    match eff {
        CombatEffect::CreditKill { slot } => {
            if slot < MAX_OBJECTS {
                pool.slots[slot].kills = pool.slots[slot].kills.wrapping_add(1);
            }
        }
        CombatEffect::CreditAttack { slot, dmg } => {
            if slot < MAX_OBJECTS {
                pool.slots[slot].total_attack = pool.slots[slot].total_attack.wrapping_add(dmg);
            }
        }
        CombatEffect::SetShaking { slot, val } => {
            if slot < MAX_OBJECTS {
                pool.slots[slot].shaking = val;
            }
        }
        CombatEffect::NegatePositiveShaking { slot } => {
            if slot < MAX_OBJECTS && pool.slots[slot].shaking > 0 {
                pool.slots[slot].shaking = -pool.slots[slot].shaking;
            }
        }
        CombatEffect::SetVrest {
            target_slot,
            source_slot,
            val,
        } => {
            if target_slot < MAX_OBJECTS && source_slot < MAX_OBJECTS {
                pool.slots[target_slot].vrest_of_objects[source_slot] = val;
            }
        }
        CombatEffect::DropHeavyWeapon {
            weapon_slot,
            frame_id1,
            y_vel,
        } => {
            if weapon_slot < MAX_OBJECTS {
                let w = &mut pool.slots[weapon_slot];
                w.weapon_type = 0;
                w.frame_id1 = frame_id1;
                w.y_velocity = y_vel;
            }
        }
        CombatEffect::Despawn { slot } => {
            if slot < MAX_OBJECTS {
                pool.exists[slot] = false;
            }
        }
        CombatEffect::AddSpark { owner_slot, spark } => {
            if owner_slot < MAX_OBJECTS {
                let so = &mut pool.slots[owner_slot];
                if so.spark_count < so.sparks.len() {
                    let idx = so.spark_count;
                    so.sparks[idx] = spark;
                    so.spark_count = idx + 1;
                }
            }
        }
    }
}

#[inline]
fn credit_owner_slot(pool: &ObjectPool, attacker_slot: usize) -> usize {
    let owner = pool.slots[attacker_slot].owner;
    if owner >= 0 && (owner as usize) < MAX_OBJECTS {
        owner as usize
    } else {
        attacker_slot
    }
}

#[inline]
fn push_item_sound(audio: &mut Vec<AudioEvent>, world_x: i32, sound_id: i32) {
    if sound_id >= 0 {
        audio.push(AudioEvent::ItemSound { world_x, sound_id });
    }
}

/// 1:1 Lift of `0x00417400` (`global_t::does_attack_success`) with `i64` overflow-safe geometry
/// and `FileTraits` capability checks.
pub fn does_attack_success(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    attacker_slot: ObjSlot,
    injured_slot: ObjSlot,
    mode: u32,
) {
    let (aid, iid) = (attacker_slot.as_usize(), injured_slot.as_usize());
    if aid == iid
        || aid >= MAX_OBJECTS
        || iid >= MAX_OBJECTS
        || !pool.exists[aid]
        || !pool.exists[iid]
    {
        return;
    }

    let (att_fidx, inj_fidx) = (pool.slots[aid].file_idx, pool.slots[iid].file_idx);
    let (Some(att_file), Some(inj_file)) = (db.file(att_fidx), db.file(inj_fidx)) else {
        return;
    };
    let att_traits = db.traits(att_fidx);

    let a_fid4 = pool.slots[aid].frame_id4 as usize;
    let i_fid4 = pool.slots[iid].frame_id4 as usize;
    let (Some(a_f4), Some(i_f4)) = (
        att_file.frames.get_or_blank(a_fid4),
        inj_file.frames.get_or_blank(i_fid4),
    ) else {
        return;
    };
    let a_itrs = a_f4.itrs(&att_file.frames);
    let i_bdys = i_f4.bdys(&inj_file.frames);
    if a_itrs.is_empty() || i_bdys.is_empty() {
        return;
    }

    let i_hidden = if hidden_body::is_found_by(db, att_fidx) {
        hidden_body::hidden_body(db, inj_fidx, i_f4)
    } else {
        None
    };

    let a_fid1 = pool.slots[aid].frame_id1 as usize;
    let i_fid1 = pool.slots[iid].frame_id1 as usize;
    let a_f1 = att_file.frames.get_or_blank(a_fid1).unwrap_or(a_f4);
    let i_f1 = inj_file.frames.get_or_blank(i_fid1).unwrap_or(i_f4);
    let a_f3 = att_file
        .frames
        .get_or_blank(pool.slots[aid].frame_id3 as usize)
        .unwrap_or(a_f4);
    let i_f3 = inj_file
        .frames
        .get_or_blank(pool.slots[iid].frame_id3 as usize)
        .unwrap_or(i_f4);

    // Pre-fetch holder metadata if attacker is a held weapon (avoids extra borrows inside pair_mut)
    let holder_info = {
        let h_id = pool.slots[aid].holder_id;
        if h_id >= 0 && (h_id as usize) < MAX_OBJECTS && pool.exists[h_id as usize] {
            let h = &pool.slots[h_id as usize];
            db.file(h.file_idx)
                .map(|hf| (h_id, h.team, h.x, hf.obj_type, h.frame_id1))
        } else {
            None
        }
    };

    let att_is_convertible_ball = att_traits
        .map(|t| t.energy_convert.convertible_to_freeze_ball)
        .unwrap_or(false);
    let inj_is_freeze_ball = is_freeze_ball(inj_file, db.traits(inj_fidx));
    let att_can_rescue_weapon = att_traits
        .map(|t| t.weapon_physics.allow_stage_rescue)
        .unwrap_or(false);

    let (attacker, injured) = pool.pair_mut(attacker_slot, injured_slot).unwrap();
    let i_frozen = injured.is_frozen_in(injured.frame_id1);

    for (itr_id, itr) in a_itrs.iter().enumerate() {
        for bdy in i_bdys.iter().chain(&i_hidden) {
            if att_is_convertible_ball && inj_is_freeze_ball && itr.kind != ITR_FORCEFIELD {
                break;
            }
            if itr.kind == ITR_CATCH && inj_file.obj_type != TYPE_CHARACTER {
                break;
            }

            if itr.kind == ITR_NORMAL_ATTACK {
                if itr.effect == EFFECT_SHINING && inj_file.obj_type == TYPE_CHARACTER {
                    break;
                }
                if itr.effect == EFFECT_FIRE_NO_SOUND
                    && (inj_file.obj_type != TYPE_CHARACTER
                        || i_f3.state == STATE_BURNING
                        || i_f3.state == STATE_FIRE_RUN)
                {
                    break;
                }
                if itr.effect == EFFECT_FIRE_JULIAN
                    && (i_f3.state == STATE_BURNING || i_f3.state == STATE_FIRE_RUN)
                {
                    break;
                }
                if itr.effect == EFFECT_FREEZE && ((200..=202).contains(&i_fid1) || i_frozen) {
                    break;
                }
                if itr.effect == EFFECT_FIRE
                    && a_f3.state == STATE_FIRE_RUN
                    && i_f3.state == STATE_BURNING
                {
                    break;
                }
            }

            if itr.kind == ITR_HEAL && inj_file.obj_type != TYPE_CHARACTER {
                break;
            }
            if injured.is_invincible() && itr.kind != ITR_HEAL && itr.kind != ITR_FREEZE {
                break;
            }

            if (itr.kind < 4
                || itr.kind == ITR_SUPER_PUNCH
                || (itr.kind == ITR_FORCEFIELD && inj_file.obj_type == TYPE_CHARACTER)
                || itr.kind == ITR_FLUTE
                || itr.kind == ITR_FLOAT
                || itr.kind == ITR_WHIRLWIND_ICE
                || itr.kind == ITR_WHIRLWIND_WIND)
                && i_f1.state != STATE_ICE
                && !i_frozen
                && i_f1.state != STATE_PICKED_CAUGHT
                && (inj_file.original_id != FREEZE_COLUMN_DAT
                    || (att_file.original_id == FREEZE_COLUMN_DAT
                        && (i_fid1 % 10 != 5 || !a_fid1.is_multiple_of(10))))
                && attacker.team == injured.team
                && attacker.team != 0
                && itr.kind != ITR_HEAL
                && (a_f1.state != STATE_BURNING
                    || itr.effect == EFFECT_FIRE_JULIAN
                    || itr.effect == EFFECT_FIRE_EXPLODE)
                && (att_file.obj_type != TYPE_CHARACTER
                    || inj_file.obj_type != TYPE_ATTACK
                    || attacker.facing == injured.facing)
                && !matches!(
                    inj_file.obj_type,
                    TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
                )
            {
                break;
            }

            if itr.kind == ITR_WEAPON_STRENGTH {
                if attacker.weapon_type >= 0 {
                    break;
                }
                let Some((h_id, h_team, _h_x, _h_type, h_fid1)) = holder_info else {
                    break;
                };
                // A weapon that is not swung goes on to the test of the hit. It hits nobody, and may
                // take the random number that settles which of two objects at the same depth strikes.
                if h_id == iid as i32 {
                    break;
                }
                if h_team == injured.team
                    && h_team != 0
                    && i_f1.state != STATE_ICE
                    && !i_frozen
                    && !matches!(
                        inj_file.obj_type,
                        TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
                    )
                    && (inj_file.original_id != FREEZE_COLUMN_DAT
                        || (att_file.original_id == FREEZE_COLUMN_DAT
                            && (i_fid1 % 10 != 5 || h_fid1 % 10 != 0)))
                {
                    break;
                }
            }

            // Overflow-safe i64 world-space BDY / ITR coordinates
            let bdy_left = if injured.facing == FACING_RIGHT {
                i64::from(bdy.x) + (i64::from(injured.x) - i64::from(i_f4.centerx))
            } else {
                ((i64::from(i_f4.centerx) + i64::from(injured.x)) - i64::from(bdy.w))
                    - i64::from(bdy.x)
            };
            let bdy_top = i64::from(bdy.y) + (i64::from(injured.y) - i64::from(i_f4.centery));

            let itr_left = if attacker.facing == FACING_RIGHT {
                i64::from(itr.x) + (i64::from(attacker.x) - i64::from(a_f4.centerx))
            } else {
                ((i64::from(attacker.x) + i64::from(a_f4.centerx)) - i64::from(itr.w))
                    - i64::from(itr.x)
            };
            let itr_top = i64::from(itr.y) + (i64::from(attacker.y) - i64::from(a_f4.centery));

            let zwidth = if itr.zwidth != 0 {
                itr.zwidth as i32
            } else {
                15
            };
            if (attacker.z - injured.z).abs() >= zwidth {
                continue;
            }
            if !is_itr_bdy_overlap(
                bdy_left,
                bdy_top,
                i64::from(bdy.w),
                i64::from(bdy.h),
                itr_left,
                itr_top,
                i64::from(itr.w),
                i64::from(itr.h),
            ) {
                continue;
            }

            let mut hit_fail = false;
            if i_f1.state == STATE_FALLING
                && itr.fall <= 40
                && itr.kind != ITR_FLUTE
                && itr.kind != ITR_FLOAT
            {
                hit_fail = true;
            }

            if mode == 1 {
                let mut can_rescue = (att_file.obj_type == TYPE_CHARACTER || att_can_rescue_weapon)
                    && attacker.team != 5;
                if attacker.weapon_type != 0 {
                    if let Some((_hid, h_team, _hx, h_type, _)) = holder_info {
                        if h_type == TYPE_CHARACTER && h_team != 5 {
                            can_rescue = true;
                        }
                    }
                }
                if bdy.kind >= 1000 && !can_rescue {
                    hit_fail = true;
                }
            }

            if itr.vrest != 0
                || itr.kind == ITR_CATCH_INJURED
                || itr.kind == ITR_PICK_UP_WEAPON
                || itr.kind == ITR_ROWING_PICK
                || (i_f4.state == 1004 && (att_file.obj_type < 1 || attacker.weapon_type < 0))
                || hit_fail
            {
                if attacker.successful_attacks >= 20 || hit_fail {
                    continue;
                }

                let mut flag = 0i32;
                if i_f4.state == 1004
                    && (att_file.obj_type < 1 || attacker.weapon_type < 0)
                    && itr.kind != ITR_PICK_UP_WEAPON
                    && itr.kind != ITR_ROWING_PICK
                    && itr.kind != ITR_FLUTE
                {
                    flag = 2;
                }

                if itr.kind == ITR_CATCH_INJURED {
                    let dist_x = (attacker.x - injured.x).abs();
                    if dist_x < injured.vulnerable_distance
                        || (dist_x == injured.vulnerable_distance && rng.next(0x86, 2) == 0)
                    {
                        injured.vulnerable_distance = dist_x;
                    } else {
                        flag = 2;
                    }
                }

                if itr.kind == ITR_THROWN
                    && (attacker.thrown_injury != 0 || attacker.fall != 0)
                    && flag != 2
                {
                    flag = 1;
                }

                // Binary-verified: ITR_CATCH_INJURED checks STATE_DIZZY (16)
                if itr.kind == ITR_CATCH_INJURED
                    && ((attacker.click_right && attacker.x < injured.x)
                        || (attacker.click_left && injured.x <= attacker.x))
                    && i_f1.state == STATE_DIZZY
                {
                    if flag != 2 {
                        flag = 1;
                    }
                } else if itr.kind != ITR_CATCH_INJURED
                    && itr.kind != ITR_PICK_UP_WEAPON
                    && itr.kind != ITR_ROWING_PICK
                    && flag != 2
                {
                    flag = 1;
                }

                if itr.kind == ITR_PICK_UP_WEAPON {
                    if attacker.weapon_type == 0
                        && attacker.click_attack
                        && !attacker.holding_attack
                        && i_f1.state == 1004
                        && flag != 2
                    {
                        flag = 1;
                    }
                    if attacker.click_attack
                        && !attacker.holding_attack
                        && i_f1.state == 2004
                        && flag != 2
                    {
                        flag = 1;
                    }
                }

                if (itr.kind == ITR_ROWING_PICK
                    && attacker.click_attack
                    && !attacker.holding_attack
                    && i_f1.state == 1004
                    && flag != 2)
                    || flag == 1
                {
                    let slot = attacker.successful_attacks as usize;
                    attacker.injured_of_attack[slot] = iid as i32;
                    attacker.itr_of_attack[slot] = itr_id as u8;
                    attacker.successful_attacks += 1;
                }
            } else {
                let mut dist_x = attacker.x - injured.x;
                if attacker.weapon_type < 0 {
                    if let Some((h_id, _, h_x, _, _)) = holder_info {
                        if iid as i32 != h_id {
                            dist_x = h_x - injured.x;
                        } else {
                            dist_x = 2000;
                        }
                    } else {
                        dist_x = 2000;
                    }
                }
                if dist_x < 0 {
                    dist_x = -dist_x;
                }

                if dist_x < attacker.attackable_distance
                    || (dist_x == attacker.attackable_distance && rng.next(0x85, 2) == 0)
                {
                    attacker.attackable_distance = dist_x;
                    attacker.injured_of_attack[0] = iid as i32;
                    attacker.itr_of_attack[0] = itr_id as u8;
                    attacker.successful_attacks = 1;
                }
            }
        }
    }
}

/// 1:1 Lift of `0x0042e100` (`global_t::attack_process`) using `pair_mut` + stack-backed
/// `CombatEffectBuf` and `FileTraits` capability descriptors.
pub fn attack_process(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    visual_rng: &mut VisualRng,
    audio: &mut Vec<AudioEvent>,
    attacker_slot: ObjSlot,
    counter_12: i32,
) {
    let aid = attacker_slot.as_usize();
    if aid >= MAX_OBJECTS || !pool.exists[aid] {
        return;
    }
    let total_hits = pool.slots[aid].successful_attacks;
    if total_hits < 1 {
        return;
    }

    let att_fidx = pool.slots[aid].file_idx;
    let Some(att_file) = db.file(att_fidx) else {
        return;
    };
    let att_traits = db.traits(att_fidx);

    let a_fid4 = if (pool.slots[aid].frame_id4 as usize) < MAX_FRAMES {
        pool.slots[aid].frame_id4 as usize
    } else {
        pool.slots[aid].frame_id1 as usize
    };
    let Some(a_f4) = att_file.frames.get_or_blank(a_fid4) else {
        return;
    };
    let a_itrs = a_f4.itrs(&att_file.frames);
    let mut effects = CombatEffectBuf::new();

    for hit_idx in 0..(total_hits as usize).min(20) {
        let itr_idx = pool.slots[aid].itr_of_attack[hit_idx] as i8;
        if itr_idx < 0 || (itr_idx as usize) >= a_itrs.len() {
            break;
        }
        let injured_id = pool.slots[aid].injured_of_attack[hit_idx];
        if injured_id < 0 || (injured_id as usize) >= MAX_OBJECTS {
            continue;
        }
        let iid = injured_id as usize;
        if iid == aid || !pool.exists[iid] {
            continue;
        }
        let inj_fidx = pool.slots[iid].file_idx;
        let Some(inj_file) = db.file(inj_fidx) else {
            continue;
        };
        let inj_traits = db.traits(inj_fidx);

        if (pool.slots[iid].vrest_of_objects[aid] as i8) > 0 {
            continue;
        }
        if pool.slots[aid].flag_eb != 0 && inj_file.obj_type == TYPE_CHARACTER {
            return;
        }

        let i_fid1 = pool.slots[iid].frame_id1 as usize;
        let i_fid4 = pool.slots[iid].frame_id4 as usize;
        let (Some(inj_f1), Some(inj_f4)) = (
            inj_file.frames.get_or_blank(i_fid1),
            inj_file.frames.get_or_blank(i_fid4),
        ) else {
            continue;
        };
        let inj_f3 = inj_file
            .frames
            .get_or_blank(pool.slots[iid].frame_id3 as usize)
            .unwrap_or(inj_f1);

        // Non-hurtable caught victim guard
        if inj_f4.cpoint.kind == 2 {
            let c_id = pool.slots[iid].cpoint_caught;
            if c_id >= 0 && (c_id as usize) < MAX_OBJECTS {
                let c_obj = &pool.slots[c_id as usize];
                if c_obj.cpoint_catcher == injured_id {
                    if let Some(cf) = db.file(c_obj.file_idx) {
                        if let Some(cf4) = cf.frames.get_or_blank(c_obj.frame_id4 as usize) {
                            if cf4.cpoint.hurtable == 0 {
                                continue;
                            }
                        }
                    }
                }
            }
        }

        let raw_itr = &a_itrs[itr_idx as usize];
        if raw_itr.kind == ITR_NORMAL_ATTACK
            && raw_itr.effect == EFFECT_FIRE_JULIAN
            && (inj_f1.state == STATE_BURNING || inj_f1.state == STATE_FIRE_RUN)
        {
            return;
        }

        // Resolve ITR_WEAPON_STRENGTH (kind == 5) from held weapon's 1-based attacking_itrs[1..=4]
        let mut eff = raw_itr.clone();
        let mut att_holder_team_owner: Option<(usize, u32, i32)> = None;
        if pool.slots[aid].weapon_type < 0 {
            let h_id = pool.slots[aid].holder_id;
            if h_id >= 0 && (h_id as usize) < MAX_OBJECTS && pool.exists[h_id as usize] {
                let h = &pool.slots[h_id as usize];
                att_holder_team_owner = Some((h_id as usize, h.team, h.owner));
                if raw_itr.kind == ITR_WEAPON_STRENGTH
                    && h.weapon_id == aid as i32
                    && h_id != injured_id
                {
                    if let Some(hf) = db.file(h.file_idx) {
                        let hf_id = if (h.frame_id4 as usize) < MAX_FRAMES {
                            h.frame_id4 as usize
                        } else {
                            h.frame_id1 as usize
                        };
                        let atk_idx = hf
                            .frames
                            .get(hf_id)
                            .map(|f| f.wpoint.attacking)
                            .unwrap_or(0) as usize;
                        if (1..=4).contains(&atk_idx) {
                            let src = &att_file.attacking_itrs[atk_idx];
                            eff.kind = ITR_NORMAL_ATTACK;
                            eff.dvx = src.dvx;
                            eff.dvy = src.dvy;
                            eff.fall = src.fall;
                            eff.arest = src.arest;
                            eff.vrest = src.vrest;
                            eff.respond = src.respond;
                            eff.effect = src.effect;
                            eff.catching_act_1 = src.catching_act_1;
                            eff.catching_act_2 = src.catching_act_2;
                            eff.caught_act_1 = src.caught_act_1;
                            eff.caught_act_2 = src.caught_act_2;
                            eff.bdefend = src.bdefend;
                            eff.injury = src.injury;
                            eff.zwidth = src.zwidth;
                        }
                    }
                }
            }
        }

        if pool.slots[aid].thrown_injury > 0 && eff.kind == ITR_THROWN {
            eff.kind = ITR_NORMAL_ATTACK;
            if (pool.slots[aid].x_velocity > 0.0 && pool.slots[aid].facing == FACING_LEFT)
                || (pool.slots[aid].x_velocity < 0.0 && pool.slots[aid].facing == FACING_RIGHT)
            {
                eff.dvx = -eff.dvx;
            }
        }

        // Somebody from another edition may have no frame to be held in. Then the grab is a mere hit.
        // One that they cannot go along with passes by.
        let grabbed = if matches!(eff.kind, ITR_CATCH | ITR_CATCH_INJURED) {
            let act = eff.caught_act_1;
            let act = if (act as usize) < MAX_FRAMES { act } else { 0 };
            let pose = Pose::of_victim(db, att_fidx, inj_fidx, act);
            match pose {
                None => eff.kind = ITR_NORMAL_ATTACK,
                Some(_) if !Pose::follows(db, att_fidx, inj_fidx, eff.catching_act_1) => continue,
                Some(_) => {}
            }
            pose
        } else {
            None
        };

        // Pre-query injured's held weapon / catcher / credit owner before pair_mut
        let credit_slot = credit_owner_slot(pool, aid);
        let inj_held_weapon: Option<(usize, i32)> = {
            let wid = pool.slots[iid].weapon_id;
            if pool.slots[iid].weapon_type > 0 && wid >= 0 && (wid as usize) < MAX_OBJECTS {
                let w = &pool.slots[wid as usize];
                if w.holder_id == injured_id {
                    Some((wid as usize, w.weapon_type))
                } else {
                    None
                }
            } else {
                None
            }
        };
        let inj_catcher_matches = {
            let cid = pool.slots[iid].cpoint_caught;
            cid >= 0
                && (cid as usize) < MAX_OBJECTS
                && pool.slots[cid as usize].cpoint_catcher == injured_id
        };

        // Force victim to drop heavy weapon on normal hit
        if pool.slots[iid].weapon_type == 2 && eff.kind == ITR_NORMAL_ATTACK {
            if let Some((wid, -2)) = inj_held_weapon {
                pool.slots[aid].vrest_of_objects[wid] = 45;
                pool.slots[iid].weapon_type = 0;
                pool.slots[iid].vrest_of_objects[wid] = 30;
                let rf = rng.next(0xec, 6) as u32;
                effects.push(CombatEffect::DropHeavyWeapon {
                    weapon_slot: wid,
                    frame_id1: rf,
                    y_vel: -1.0,
                });
                effects.apply_all(pool);
            }
        }

        if inj_file.obj_type == TYPE_HEAVY_WEAPON {
            eff.dvx /= 2;
            eff.dvy /= 2;
        }

        if eff.kind == ITR_FORCEFIELD
            && (inj_file.obj_type == TYPE_CHARACTER || inj_f1.state == 1002 || inj_f1.state == 2000)
        {
            eff.kind = ITR_NORMAL_ATTACK;
            if inj_file.obj_type == TYPE_CHARACTER {
                pool.slots[aid].hp = 0;
            }
        }

        let a_fid1 = pool.slots[aid].frame_id1 as usize;
        let att_f1 = att_file.frames.get_or_blank(a_fid1).unwrap_or(a_f4);

        let mut early_return = false;
        let mut need_spark: Option<(usize, HitSpark)> = None;

        {
            let (attacker, injured) = pool.pair_mut(attacker_slot, ObjSlot(iid as u16)).unwrap();
            let inj_s1 = injured.state_in(injured.frame_id1, inj_f1.state);
            let inj_s4 = injured.state_in(injured.frame_id4, inj_f4.state);

            if eff.kind == ITR_NORMAL_ATTACK {
                let mut is_bleed = 0i32;
                let defended = inj_file.obj_type == TYPE_CHARACTER
                    && is_defended_hit(
                        attacker, att_traits, injured, inj_traits, inj_s1, inj_s4, &eff,
                    );

                if goes_on_at_chest(att_file, injured, inj_file, inj_s1, defended, &eff) {
                    // A blow that is warded off does a tenth, which leaves nothing of so little.
                    if !defended {
                        let dmg = injury_to(injured, &eff);
                        hurt(injured, inj_file.obj_type, dmg, credit_slot, &mut effects);
                        injured.fall += fall_of(&eff);
                    }
                    // The chest itself goes on as after a blow, so it comes round as often.
                    attacker.shaking = 3;
                    attacker.arest = eff.arest as i32;
                    injured.vrest_of_objects[aid] = eff.vrest as u8;
                } else if defended {
                    apply_defended_hit(
                        attacker,
                        aid,
                        att_file,
                        att_f1,
                        injured,
                        inj_file,
                        inj_f4.state,
                        inj_traits,
                        &eff,
                        credit_slot,
                        att_holder_team_owner.map(|(h, _, _)| h),
                        rng,
                        audio,
                        &mut effects,
                    );
                } else {
                    let ok = apply_plain_hit(
                        db,
                        attacker,
                        aid,
                        att_file,
                        att_f1,
                        att_traits,
                        injured,
                        iid,
                        inj_file,
                        inj_f1,
                        inj_f3,
                        inj_f4,
                        inj_traits,
                        &eff,
                        credit_slot,
                        att_holder_team_owner,
                        inj_held_weapon,
                        inj_catcher_matches,
                        rng,
                        audio,
                        &mut effects,
                        &mut is_bleed,
                    );
                    if !ok {
                        early_return = true;
                    }
                }

                if !early_return {
                    // Compute spark position using i64 math + VisualRng
                    let spark_owner_idx =
                        if injured.z < attacker.z || (injured.z == attacker.z && iid < aid) {
                            aid
                        } else {
                            iid
                        };
                    let sx = if attacker.facing == FACING_RIGHT {
                        let raw = (i64::from(attacker.x) - i64::from(att_f1.centerx))
                            + i64::from(eff.w)
                            + i64::from(eff.x);
                        raw.min(i64::from(injured.x))
                    } else {
                        let raw = ((i64::from(att_f1.centerx) - i64::from(eff.w))
                            - i64::from(eff.x))
                            + i64::from(attacker.x);
                        raw.max(i64::from(injured.x))
                    };
                    let mut sy = (i64::from(eff.h) / 2 + i64::from(attacker.y) + i64::from(eff.y))
                        - i64::from(att_f1.centery);
                    let min_y = i64::from(injured.y) - i64::from(att_f1.centery);
                    if sy < min_y || i64::from(injured.y) < sy {
                        let clamp_y = if sy < min_y {
                            min_y
                        } else {
                            i64::from(injured.y)
                        };
                        sy = (sy + clamp_y) / 2;
                    }
                    let jx = i64::from(visual_rng.next_range(9) as i32 - 4);
                    let jy = i64::from(visual_rng.next_range(9) as i32 - 4);
                    let spark = HitSpark {
                        x: clamp_spark_coord(sx + jx),
                        y: clamp_spark_coord(sy + i64::from(attacker.z) + jy),
                        kind: is_bleed * 20 + if eff.fall < 61 { 10 } else { 0 },
                    };
                    need_spark = Some((spark_owner_idx, spark));
                }
            } else if let Some(pose) = grabbed {
                apply_catch_grab(
                    attacker, aid as i32, att_file, injured, injured_id, inj_file, &eff, pose,
                );
            } else {
                apply_non_zero_itr(
                    db,
                    attacker,
                    aid,
                    injured,
                    iid,
                    inj_file,
                    inj_f1.state,
                    inj_traits,
                    &eff,
                    counter_12,
                    credit_slot,
                    inj_held_weapon,
                    rng,
                    audio,
                    &mut effects,
                );
            }
        }

        if let Some((owner_slot, spark)) = need_spark {
            effects.push(CombatEffect::AddSpark { owner_slot, spark });
        }
        effects.apply_all(pool);
        if early_return {
            return;
        }
    }
}

fn should_defend_with_armor(
    att_traits: Option<&lf2_data::FileTraits>,
    injured: &Object,
    inj_traits: Option<&lf2_data::FileTraits>,
    inj_s1: u32,
    inj_s4: u32,
    eff: &Itr,
) -> bool {
    if eff.bdefend == 100 || matches!(inj_s4, 8 | 11 | 12 | 13 | 14 | 16 | 18) {
        return false;
    }
    let Some(armor) = inj_traits.and_then(|t| t.super_armor) else {
        return false;
    };
    let pierce = att_traits
        .map(|t| t.armor_piercing.bypass_super_armor)
        .unwrap_or(false);
    if pierce {
        return false;
    }
    let elem = eff.effect / 10 == 2
        || eff.effect / 10 == 3
        || eff.effect == EFFECT_FIRE
        || eff.effect == EFFECT_ICE;
    if elem && !armor.immune_elemental {
        return false;
    }
    if injured.bdefend > armor.max_bdefend as i32 {
        return false;
    }
    if armor.active_states_only.is_some() || armor.active_below_frame.is_some() {
        let frame_ok = armor
            .active_below_frame
            .map(|limit| injured.frame_id1 < limit)
            .unwrap_or(false);
        let state_ok = armor
            .active_states_only
            .map(|states| states.contains(&inj_s1))
            .unwrap_or(false);
        if !frame_ok && !state_ok {
            return false;
        }
    }
    true
}

fn is_defended_hit(
    attacker: &Object,
    att_traits: Option<&lf2_data::FileTraits>,
    injured: &Object,
    inj_traits: Option<&lf2_data::FileTraits>,
    inj_s1: u32,
    inj_s4: u32,
    eff: &Itr,
) -> bool {
    if should_defend_with_armor(att_traits, injured, inj_traits, inj_s1, inj_s4, eff) {
        return true;
    }
    let defendable_behind = att_traits
        .map(|t| t.weapon_physics.defendable_from_behind)
        .unwrap_or(false);
    inj_s4 == STATE_DEFEND
        && (eff.bdefend as i32) < 61
        && (attacker.facing != injured.facing || eff.dvx < 0 || defendable_behind)
        && injured.hp > 0
}

/// Whether an object is a ball that turns other balls into its like. In NTSD the number belongs to
/// something else.
fn is_freeze_ball(file: &lf2_data::FileDef, traits: Option<&lf2_data::FileTraits>) -> bool {
    file.original_id == FREEZE_BALL_DAT
        && traits.is_some_and(|t| t.energy_convert.converts_energy_balls_to.is_some())
}

/// The injury of an attack to somebody with this much armour. Below zero it heals.
fn injury_to(injured: &Object, eff: &Itr) -> i32 {
    if injured.armor_multiplier > 0 {
        (eff.injury * 100) / (injured.armor_multiplier as i32)
    } else {
        eff.injury
    }
}

fn hurt(
    injured: &mut Object,
    injured_type: u32,
    dmg: i32,
    credit_slot: usize,
    effects: &mut CombatEffectBuf,
) {
    let counts = injured_type == TYPE_CHARACTER && injured.clone == -1;
    if injured.hp > 0 && injured.hp <= dmg && counts {
        effects.push(CombatEffect::CreditKill { slot: credit_slot });
    }
    injured.hp -= dmg;
    injured.dark_hp -= dmg / 3;
    injured.hp_lost = injured.hp_lost.wrapping_add(dmg as u32);
    if counts {
        effects.push(CombatEffect::CreditAttack {
            slot: credit_slot,
            dmg: dmg as u32,
        });
    }
}

/// What an attack brings somebody closer to being knocked down.
fn fall_of(eff: &Itr) -> i32 {
    if eff.fall == 0 {
        20
    } else {
        eff.fall
    }
}

/// Whether somebody goes on with what they are doing when an open chest of Kate's editions touches them.
/// Some chests heal, some are traps and hurt. Either kind touches whoever is next to it every 15 ticks.
/// In the original each touch starts over what they are doing, and whatever takes longer never ends: a
/// daze, a stagger between two chests, a long move of somebody in armour. They can do nothing about it.
///
/// Whoever is free to act still staggers, and the touch that takes the last HP still knocks down. So does
/// a blow that is no mere touch: Tobi of NTSD is an object of the same type. Somebody in armour who is
/// held has nothing of their own to go on with, and a touch may free them.
fn goes_on_at_chest(
    att_file: &lf2_data::FileDef,
    injured: &Object,
    inj_file: &lf2_data::FileDef,
    inj_state: u32,
    defended: bool,
    eff: &Itr,
) -> bool {
    let (dmg, fall) = if defended {
        (0, 0)
    } else {
        (injury_to(injured, eff), injured.fall)
    };
    att_file.obj_type == TYPE_CRIMINAL
        && inj_file.obj_type == TYPE_CHARACTER
        && injured.hp > dmg.max(0)
        && fall + fall_of(eff) <= 60
        && match inj_state {
            STATE_INJURED_1 | STATE_DIZZY => true,
            STATE_PICKED_CAUGHT => false,
            _ => defended,
        }
}

#[allow(clippy::too_many_arguments)]
fn apply_plain_hit(
    db: &AssetDb,
    attacker: &mut Object,
    aid: usize,
    att_file: &lf2_data::FileDef,
    att_f1: &lf2_data::FrameDef,
    att_traits: Option<&lf2_data::FileTraits>,
    injured: &mut Object,
    iid: usize,
    inj_file: &lf2_data::FileDef,
    inj_f1: &lf2_data::FrameDef,
    inj_f3: &lf2_data::FrameDef,
    inj_f4: &lf2_data::FrameDef,
    inj_traits: Option<&lf2_data::FileTraits>,
    eff: &Itr,
    credit_slot: usize,
    att_holder: Option<(usize, u32, i32)>,
    inj_held_weapon: Option<(usize, i32)>,
    inj_catcher_matches: bool,
    rng: &mut Lf2Prng,
    audio: &mut Vec<AudioEvent>,
    effects: &mut CombatEffectBuf,
    out_is_bleed: &mut i32,
) -> bool {
    injured.bdefend = 45;
    let was_frozen = inj_f3.state == STATE_ICE || injured.is_solid_in(injured.frame_id3);

    // Criminal hostage rescue. They belong to the stages of the edition being played, whose guests
    // have other numbers.
    if inj_file.id == CRIMINAL_DAT {
        let bdys = inj_f1.bdys(&inj_file.frames);
        if bdys.is_empty() || bdys[0].kind < 1001 {
            return false;
        }
        injured.team = 1;
        let rescued = bdys[0].kind - 1000;
        injured.frame_id1 = if (rescued as usize) < MAX_FRAMES {
            rescued
        } else {
            0
        };
        attacker.shaking = 3;
        injured.shaking = -3;
        return false;
    }

    let injured_type = inj_file.obj_type;
    if injured_type != TYPE_DRINK {
        let dmg = injury_to(injured, eff);
        hurt(injured, injured_type, dmg, credit_slot, effects);
    }

    if injured.hp < 1 || eff.effect == EFFECT_SHINING {
        injured.fall = 80;
    }

    if matches!(
        injured_type,
        TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
    ) {
        injured.weapon_hp -= eff.injury;
        if eff.bdefend == 100 {
            injured.weapon_hp = -1;
        }
    }

    if injured_type != TYPE_HEAVY_WEAPON || eff.fall > 40 {
        injured.attacks += 1;
    }

    // Poison and the like take from `fall`, below zero too. Whoever has none left is hurt without a
    // stagger, and takes that much more to be knocked down later.
    injured.fall += fall_of(eff);

    if was_frozen
        || inj_f4.state == STATE_FALLING
        || matches!(
            injured_type,
            TYPE_LIGHT_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK | TYPE_HEAVY_WEAPON
        )
    {
        injured.fall = 80;
    }

    if injured_type != TYPE_ATTACK {
        if injured.fall > 60 {
            injured.fall = 80;
        } else if injured.fall > 40 {
            injured.frame_id1 = 226;
            injured.fall = 60;
            if injured.y < 0 {
                injured.fall = 80;
            }
        } else if injured.fall > 20 {
            injured.frame_id1 = if injured.facing == attacker.facing {
                224
            } else {
                222
            };
            injured.fall = 40;
            if injured.y < 0 {
                injured.fall = 80;
            }
        } else if injured.fall > 0 {
            injured.put_into(220);
            injured.fall = 20;
            if injured.y < 0 {
                injured.frame_id1 = if injured.facing == attacker.facing {
                    224
                } else {
                    222
                };
            }
        }
    }

    if att_file.obj_type == TYPE_ATTACK {
        push_item_sound(audio, attacker.x, att_file.weapon_broken_sound_id);
    }
    if injured_type == TYPE_CHARACTER {
        if eff.effect == EFFECT_PUNCH {
            audio.push(AudioEvent::FixedSound {
                world_x: injured.x,
                fixed_id: if injured.fall == 80 { 2 } else { 0 },
            });
        } else if eff.effect == EFFECT_BLEED {
            *out_is_bleed = 1;
            audio.push(AudioEvent::FixedSound {
                world_x: injured.x,
                fixed_id: if injured.fall == 80 { 12 } else { 11 },
            });
            audio.push(AudioEvent::FixedSound {
                world_x: injured.x,
                fixed_id: if injured.fall == 80 { 2 } else { 0 },
            });
        }
    } else if injured_type > 0 {
        push_item_sound(audio, injured.x, inj_file.weapon_hit_sound_id);
    }

    // Horizontal knockback accumulation
    if injured.fall == 80 && injured.x_velocity > -5.0 && injured.x_velocity < 5.0 && eff.dvx == 0 {
        if att_f1.state == 2000 {
            injured.pic_x_gain += 5.0;
        } else {
            injured.pic_x_gain += if attacker.facing == FACING_RIGHT {
                5.0
            } else {
                -5.0
            };
        }
    } else if att_f1.state == 2000 {
        if attacker.x < injured.x {
            injured.pic_x_gain += f64::from(eff.dvx);
        } else {
            injured.pic_x_gain -= f64::from(eff.dvx);
        }
    } else if injured_type == TYPE_THROW_WEAPON || injured_type == TYPE_DRINK {
        let dvx_d = f64::from(eff.dvx);
        let scaled_vx = (injured.x_velocity * 0.55).abs();
        if scaled_vx < dvx_d
            || (attacker.facing == FACING_RIGHT && injured.pic_x_gain > 0.0)
            || (attacker.facing == FACING_LEFT && injured.pic_x_gain < 0.0)
        {
            if attacker.facing == FACING_RIGHT {
                injured.pic_x_gain += dvx_d;
            } else {
                injured.pic_x_gain -= dvx_d;
            }
        } else if (attacker.facing == FACING_LEFT && injured.x_velocity > 0.0)
            || (attacker.facing == FACING_RIGHT && injured.x_velocity < 0.0)
        {
            injured.pic_x_gain = -(injured.x_velocity * 0.55);
        }
        // Stick homerun knockback boost via WeaponPhysicsSpec
        if let Some(wp) = att_traits.map(|t| t.weapon_physics) {
            if wp.hit_knockback_mult != 1.0 && attacker.weapon_type < 0 {
                injured.pic_x_gain *= wp.hit_knockback_mult;
                if let Some(sfx) = wp.hit_sfx_id {
                    audio.push(AudioEvent::FixedSound {
                        world_x: injured.x,
                        fixed_id: sfx as u32,
                    });
                }
                if injured.pic_x_gain > 0.0 && injured.pic_x_gain < wp.min_knockback {
                    injured.pic_x_gain = wp.min_knockback;
                }
                if injured.pic_x_gain < 0.0 && injured.pic_x_gain > -wp.min_knockback {
                    injured.pic_x_gain = -wp.min_knockback;
                }
            }
        }
    } else if eff.effect == EFFECT_FIRE_EXPLODE || eff.effect == EFFECT_FIRE_EXPLODE_ALT {
        if injured.x <= attacker.x {
            injured.pic_x_gain += f64::from(eff.dvx);
        } else {
            injured.pic_x_gain -= f64::from(eff.dvx);
        }
    } else if attacker.facing == FACING_RIGHT {
        injured.pic_x_gain += f64::from(eff.dvx);
    } else {
        injured.pic_x_gain -= f64::from(eff.dvx);
    }

    let inj_is_convertible = inj_traits
        .map(|t| t.energy_convert.convertible_to_freeze_ball)
        .unwrap_or(false);

    // Flying projectile hitting target (state 3000 -> frame 10). A freeze ball goes on through those
    // that it freezes, and so do two of the same edition. NTSD has something else by that number,
    // which goes by the second half of the rule only.
    let goes_through = att_file.original_id == FREEZE_BALL_DAT
        && ((inj_is_convertible && is_freeze_ball(att_file, att_traits))
            || (inj_file.original_id == FREEZE_BALL_DAT
                && inj_file.guest == att_file.guest
                && injured.frame_id1 != 40));
    if att_f1.state == 3000 && (injured_type == TYPE_CHARACTER || !goes_through) {
        attacker.frame_id1 = 10;
        attacker.wait_counter = 0;
        attacker.x_velocity = 0.0;
        attacker.z_velocity = att_file
            .frames
            .get(10)
            .map(|f| f64::from(f.dvz))
            .unwrap_or(0.0);
    }

    // Knockdown arc and falling frame
    if injured.fall == 80 {
        if eff.dvy == 0 {
            if (injured_type != TYPE_HEAVY_WEAPON && injured_type != TYPE_ATTACK) || eff.fall > 40 {
                injured.y_accl -= 7.0;
            }
        } else {
            if (injured_type != TYPE_HEAVY_WEAPON && injured_type != TYPE_ATTACK) || eff.fall > 40 {
                injured.y_accl += f64::from(eff.dvy);
            }
            if ((f64::from(injured.y) + injured.y_accl) as i32) > 0 {
                injured.y_accl = 12.0;
            }
        }

        injured.frame_id1 = if (injured.facing == FACING_RIGHT && injured.pic_x_gain <= 0.0)
            || (injured.facing == FACING_LEFT && injured.pic_x_gain >= 0.0)
        {
            180
        } else {
            186
        };

        if let Some((wid, _)) = inj_held_weapon {
            attacker.vrest_of_objects[wid] = 45;
            injured.vrest_of_objects[wid] = 30;
        }
    }

    if attacker.shaking >= 0 {
        attacker.shaking = 3;
    }
    injured.shaking = -3;

    attacker.arest = if eff.arest < 4 && eff.vrest == 0 {
        4
    } else {
        eff.arest as i32
    };
    if eff.vrest > 0 {
        injured.vrest_of_objects[aid] = eff.vrest as u8;
    }

    if inj_f4.cpoint.kind == 2
        && injured.fall != 80
        && inj_f4.cpoint.fronthurtact() != 0
        && inj_catcher_matches
    {
        let h_act = if injured.facing == attacker.facing {
            inj_f4.cpoint.backhurtact()
        } else {
            inj_f4.cpoint.fronthurtact()
        };
        if h_act >= 0 && (h_act as usize) < MAX_FRAMES {
            injured.frame_id1 = h_act as u32;
        }
    }

    if injured.fall == 80 {
        injured.fall = 0;
    }

    if let Some((h_slot, _, _)) = att_holder {
        effects.push(CombatEffect::SetShaking {
            slot: h_slot,
            val: attacker.shaking,
        });
    }

    if att_f1.state == 1002 {
        attacker.frame_id1 = rng.next(0xee, 16) as u32;
        attacker.x_velocity = -(injured.pic_x_gain * 0.5);
        attacker.y_velocity = -4.0;
        if att_file.obj_type == TYPE_THROW_WEAPON && injured_type == TYPE_THROW_WEAPON {
            attacker.pic_x_gain = -injured.pic_x_gain;
        }
    }

    if injured_type == TYPE_LIGHT_WEAPON {
        injured.flag_eb = 1;
        injured.frame_id1 = rng.next(0xef, 16) as u32;
        injured.team = attacker.team;
    }
    if injured_type == TYPE_THROW_WEAPON || injured_type == TYPE_DRINK {
        attacker.vrest_of_objects[iid] = 30;
        injured.flag_eb = 1;
        injured.frame_id1 = rng.next(0xf0, 16) as u32;
        injured.team = attacker.team;
    }
    if injured_type == TYPE_HEAVY_WEAPON {
        injured.flag_eb = 1;
        let h_vrest = if eff.fall < 41 && eff.effect != EFFECT_SHINING {
            3u8
        } else {
            19u8
        };
        if attacker.weapon_type == -2 {
            if let Some((h_slot, _, _)) = att_holder {
                effects.push(CombatEffect::SetVrest {
                    target_slot: h_slot,
                    source_slot: iid,
                    val: h_vrest,
                });
            }
        } else if att_file.obj_type != TYPE_HEAVY_WEAPON {
            attacker.vrest_of_objects[iid] = h_vrest;
        }
        injured.facing = attacker.facing;
        injured.frame_id1 = if eff.fall < 41 && injured.y >= 0 && eff.effect != EFFECT_SHINING {
            20
        } else {
            rng.next(0xf1, 6) as u32
        };
        injured.team = attacker.team;
    }

    // Edition-gated Arrow1 despawn / Biscuit zero-HP via WeaponPhysicsSpec
    if let Some(wp) = att_traits.map(|t| t.weapon_physics) {
        if wp.despawn_on_char_hit && injured_type == TYPE_CHARACTER {
            effects.push(CombatEffect::Despawn { slot: aid });
        }
        if wp.zero_hp_on_char_hit && injured_type == TYPE_CHARACTER {
            attacker.hp = 0;
        }
    }

    if injured_type == TYPE_ATTACK {
        // 0x0042e100 reads the state after the knockdown above has already picked frame 180 / 186.
        // Projectiles rarely define those, so the original sees state 0 and always deflects.
        let struck_state = if inj_file.frames.is_blank(injured.frame_id1 as usize) {
            0
        } else {
            inj_f1.state
        };
        apply_struck_projectile_reaction(
            db,
            attacker,
            aid,
            att_file,
            att_f1,
            att_traits,
            injured,
            inj_file,
            struck_state,
            inj_is_convertible,
            att_holder,
            effects,
        );
    }

    if (eff.effect == EFFECT_ICE || eff.effect == EFFECT_FREEZE)
        && injured_type == TYPE_CHARACTER
        && !was_frozen
    {
        if let Some(pose) = Pose::of_victim(db, attacker.file_idx, injured.file_idx, ICE) {
            pose.strike_afresh(injured);
        }
        audio.push(AudioEvent::FixedSound {
            world_x: injured.x,
            fixed_id: 14,
        });
    }
    if (eff.effect == EFFECT_FIRE
        || eff.effect == EFFECT_FIRE_JULIAN
        || eff.effect == EFFECT_FIRE_EXPLODE
        || (eff.effect == EFFECT_FIRE_NO_SOUND && inj_f3.state != STATE_BURNING))
        && injured_type == TYPE_CHARACTER
    {
        if let Some(pose) = Pose::of_victim(db, attacker.file_idx, injured.file_idx, FIRE) {
            pose.strike_afresh(injured);
        }
        audio.push(AudioEvent::FixedSound {
            world_x: injured.x,
            fixed_id: 16,
        });
        injured.facing = if injured.pic_x_gain < 0.0 {
            FACING_RIGHT
        } else {
            FACING_LEFT
        };
    }
    if eff.effect == EFFECT_FIRE_EXPLODE_ALT {
        audio.push(AudioEvent::FixedSound {
            world_x: injured.x,
            fixed_id: 16,
        });
    }

    true
}

#[allow(clippy::too_many_arguments)]
fn apply_struck_projectile_reaction(
    db: &AssetDb,
    attacker: &mut Object,
    aid: usize,
    att_file: &lf2_data::FileDef,
    att_f1: &lf2_data::FrameDef,
    att_traits: Option<&lf2_data::FileTraits>,
    injured: &mut Object,
    inj_file: &lf2_data::FileDef,
    inj_state: u32,
    inj_is_convertible: bool,
    att_holder: Option<(usize, u32, i32)>,
    effects: &mut CombatEffectBuf,
) {
    let att_state = att_f1.state;
    let att_conv = att_traits.and_then(|t| t.energy_convert.converts_energy_balls_to);
    // Whoever freezes a ball makes it one of their own edition.
    let frozen = |by: FileIdx| att_conv.and_then(|(ball, _)| db.resolve_ref(by, ball));

    if inj_state != 3005 && (inj_state != 3006 || att_state == 3005) {
        if let Some((_, h_team, h_owner)) = att_holder {
            injured.team = h_team;
            injured.owner = h_owner;
        } else {
            injured.team = attacker.team;
            injured.owner = attacker.owner;
        }
        injured.flag_eb = 1;
        injured.wait_counter = 0;
        injured.y_accl = 0.0;
        injured.pic_x_gain = 0.0;
        injured.z_accl = 0.0;

        if is_freeze_ball(att_file, att_traits) && inj_is_convertible {
            injured.team = attacker.team;
            injured.owner = attacker.owner;
            injured.file_idx = attacker.file_idx;
            injured.frame_id1 = 40;
            injured.frame_id2 = 40;
            injured.frame_id3 = 40;
        } else {
            let att_first_eff = att_f1.itrs(&att_file.frames).first().map(|it| it.effect);
            if (att_file.obj_type == TYPE_CHARACTER || attacker.weapon_type < 0)
                && att_f1.state != STATE_BURNING
                && att_f1.state != STATE_FIRE_RUN
                && matches!(att_first_eff, Some(e) if e != EFFECT_FIRE && e != EFFECT_FIRE_NO_SOUND)
            {
                injured.frame_id1 = 30;
                if att_conv.is_some() && att_file.obj_type == TYPE_CHARACTER && inj_is_convertible {
                    if let Some(fb_idx) = frozen(attacker.file_idx) {
                        injured.file_idx = fb_idx;
                        injured.frame_id2 = injured.frame_id1;
                        injured.frame_id3 = injured.frame_id1;
                    }
                }
            } else {
                injured.frame_id1 = 20;
            }

            if let Some((h_slot, h_team, h_owner)) = att_holder {
                injured.move_counter = h_slot as u32;
                if att_conv.is_some() && inj_is_convertible {
                    if let Some(fb_idx) = frozen(attacker.file_idx) {
                        injured.file_idx = fb_idx;
                        injured.frame_id2 = injured.frame_id1;
                        injured.frame_id3 = injured.frame_id1;
                    }
                    injured.team = h_team;
                    injured.owner = h_owner;
                }
            } else {
                injured.move_counter = aid as u32;
            }
        }
    }

    let post_inj_state = if injured.file_idx == attacker.file_idx {
        att_file
            .frames
            .get(injured.frame_id1 as usize)
            .map(|f| f.state)
            .unwrap_or(0)
    } else {
        inj_file
            .frames
            .get(injured.frame_id1 as usize)
            .map(|f| f.state)
            .unwrap_or(0)
    };
    if (post_inj_state == 3005 && att_state == 3005)
        || (post_inj_state == 3006 && att_state == 3006)
    {
        injured.frame_id1 = 20;
        injured.wait_counter = 0;
        injured.y_accl = 0.0;
        injured.pic_x_gain = 0.0;
        injured.z_accl = 0.0;

        attacker.frame_id1 = 20;
        attacker.wait_counter = 0;
        attacker.y_accl = 0.0;
        attacker.pic_x_gain = 0.0;
        attacker.z_accl = 0.0;
    }

    if let Some((h_slot, _, _)) = att_holder {
        effects.push(CombatEffect::NegatePositiveShaking { slot: h_slot });
    } else if attacker.shaking > 0 {
        attacker.shaking = -attacker.shaking;
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_defended_hit(
    attacker: &mut Object,
    aid: usize,
    att_file: &lf2_data::FileDef,
    att_f1: &lf2_data::FrameDef,
    injured: &mut Object,
    inj_file: &lf2_data::FileDef,
    inj_s4: u32,
    inj_traits: Option<&lf2_data::FileTraits>,
    eff: &Itr,
    credit_slot: usize,
    att_holder_slot: Option<usize>,
    rng: &mut Lf2Prng,
    audio: &mut Vec<AudioEvent>,
    effects: &mut CombatEffectBuf,
) {
    let injured_type = inj_file.obj_type;
    if att_file.obj_type == TYPE_ATTACK {
        push_item_sound(audio, attacker.x, att_file.weapon_broken_sound_id);
    } else if let Some(armor) = inj_traits.and_then(|t| t.super_armor) {
        if !armor.immune_elemental {
            audio.push(AudioEvent::FixedSound {
                world_x: injured.x,
                fixed_id: armor.block_sfx_id as u32,
            });
        } else {
            audio.push(AudioEvent::FixedSound {
                world_x: injured.x,
                fixed_id: 1,
            });
        }
    } else {
        audio.push(AudioEvent::FixedSound {
            world_x: injured.x,
            fixed_id: 1,
        });
    }

    if injured_type != TYPE_DRINK {
        let dmg = injury_to(injured, eff) / 10;
        hurt(injured, injured_type, dmg, credit_slot, effects);
    }

    if matches!(
        injured_type,
        TYPE_LIGHT_WEAPON | TYPE_HEAVY_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
    ) {
        injured.weapon_hp -= eff.injury;
        if eff.bdefend == 100 {
            injured.weapon_hp = -1;
        }
    }
    if injured.hp < 1 {
        injured.fall = 80;
    }

    injured.wait_counter = 0;
    injured.bdefend += eff.bdefend as i32;
    injured.attacks += 1;
    attacker.shaking = 3;
    injured.shaking = -5;

    if injured.y == 0 {
        if injured.bdefend >= 31 && inj_s4 == STATE_DEFEND {
            injured.frame_id1 = 112;
        } else if injured.frame_id1 == 110 {
            injured.frame_id1 = 111;
        }

        if injured.fall == 80
            && injured.x_velocity > -3.0
            && injured.x_velocity < 3.0
            && eff.dvx == 0
        {
            if att_f1.state == 2000 {
                injured.pic_x_gain += if attacker.x < injured.x { 6.0 } else { -6.0 };
            } else {
                injured.pic_x_gain += if attacker.facing == FACING_RIGHT {
                    3.0
                } else {
                    -3.0
                };
            }
        } else if att_f1.state == 2000 {
            if injured.x <= attacker.x {
                injured.pic_x_gain -= f64::from(eff.dvx);
            } else {
                injured.pic_x_gain += f64::from(eff.dvx);
            }
        } else if eff.effect == EFFECT_FIRE_EXPLODE || eff.effect == EFFECT_FIRE_EXPLODE_ALT {
            if injured.x <= attacker.x {
                injured.pic_x_gain += f64::from(eff.dvx);
            } else {
                injured.pic_x_gain -= f64::from(eff.dvx);
            }
        } else if attacker.facing == FACING_RIGHT {
            injured.pic_x_gain += f64::from(eff.dvx / 2);
        } else {
            injured.pic_x_gain -= f64::from(eff.dvx / 2);
        }
    } else if injured.fall == 80
        && injured.x_velocity > -6.0
        && injured.x_velocity < 6.0
        && eff.dvx <= 5
    {
        injured.pic_x_gain += if attacker.facing == FACING_RIGHT {
            6.0
        } else {
            -6.0
        };
    } else if eff.effect == EFFECT_FIRE_EXPLODE || eff.effect == EFFECT_FIRE_EXPLODE_ALT {
        if injured.x <= attacker.x {
            injured.pic_x_gain += f64::from(eff.dvx);
        } else {
            injured.pic_x_gain -= f64::from(eff.dvx);
        }
    } else if attacker.facing == FACING_RIGHT {
        injured.pic_x_gain += f64::from(eff.dvx);
    } else {
        injured.pic_x_gain -= f64::from(eff.dvx);
    }

    attacker.arest = if eff.arest < 4 && eff.vrest == 0 {
        4
    } else {
        (eff.arest as i32).min(12)
    };
    if eff.vrest > 0 {
        let vr = if eff.vrest < 5 {
            4
        } else {
            (eff.vrest as i32).min(12)
        };
        injured.vrest_of_objects[aid] = vr as u8;
    }

    if let Some(h_slot) = att_holder_slot {
        effects.push(CombatEffect::SetShaking {
            slot: h_slot,
            val: attacker.shaking,
        });
    }

    if att_f1.state == 1002 {
        attacker.frame_id1 = rng.next(0xf3, 16) as u32;
        attacker.x_velocity = -(injured.pic_x_gain * 0.5);
        attacker.y_velocity = -4.0;
        attacker.z_velocity /= -1.5;
    }
    // A heavy weapon loses speed only while it flies at the one it hit. On its way out it does not.
    if att_f1.state == 2000
        && ((injured.x < attacker.x && attacker.x_velocity < 0.0)
            || (attacker.x < injured.x && attacker.x_velocity > 0.0))
    {
        attacker.x_velocity /= 2.5;
        attacker.z_velocity /= 2.5;
    }
    if att_f1.state == 3000 {
        attacker.frame_id1 = 10;
        attacker.wait_counter = 0;
        attacker.x_velocity = 0.0;
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_non_zero_itr(
    db: &AssetDb,
    attacker: &mut Object,
    aid: usize,
    injured: &mut Object,
    iid: usize,
    inj_file: &lf2_data::FileDef,
    inj_s1: u32,
    inj_traits: Option<&lf2_data::FileTraits>,
    eff: &Itr,
    counter_12: i32,
    credit_slot: usize,
    inj_held_weapon: Option<(usize, i32)>,
    rng: &mut Lf2Prng,
    audio: &mut Vec<AudioEvent>,
    effects: &mut CombatEffectBuf,
) {
    let kind = eff.kind;
    let injured_type = inj_file.obj_type;

    if kind == ITR_SUPER_PUNCH {
        injured.can_hit_flag = 3;
        return;
    }

    let pickup_mode = inj_traits
        .map(|t| t.weapon_physics.pickup_mode)
        .unwrap_or_default();

    if kind == ITR_ROWING_PICK && attacker.weapon_type == 0 {
        attacker.weapon_type = if pickup_mode == WeaponPickupMode::ThrowableLight101 {
            101
        } else {
            1
        };
        injured.weapon_type = -1;
        injured.team = attacker.team;
        attacker.weapon_id = iid as i32;
        injured.holder_id = aid as i32;
        injured.owner = aid as i32;
        attacker.get_weapon_counter += 1;
        if injured_type == TYPE_THROW_WEAPON {
            attacker.weapon_type = 4;
            injured.weapon_type = -4;
        } else if injured_type == TYPE_DRINK {
            if injured.hp < 1 {
                attacker.weapon_type = 4;
                injured.weapon_hp = 0;
            } else {
                attacker.weapon_type = 6;
            }
            injured.weapon_type = -attacker.weapon_type;
        }
        return;
    }

    if kind == ITR_PICK_UP_WEAPON {
        match injured_type {
            TYPE_LIGHT_WEAPON => {
                attacker.frame_id1 = 115;
                attacker.weapon_type = if pickup_mode == WeaponPickupMode::ThrowableLight101 {
                    101
                } else {
                    1
                };
                injured.weapon_type = -1;
            }
            TYPE_THROW_WEAPON => {
                attacker.frame_id1 = 115;
                attacker.weapon_type = 4;
                injured.weapon_type = -4;
            }
            TYPE_DRINK => {
                attacker.frame_id1 = 115;
                if injured.hp < 1 {
                    attacker.weapon_type = 4;
                    injured.weapon_hp = 0;
                } else {
                    attacker.weapon_type = 6;
                }
                injured.weapon_type = -attacker.weapon_type;
            }
            TYPE_HEAVY_WEAPON => {
                attacker.frame_id1 = 116;
                attacker.weapon_type = 2;
                injured.weapon_type = -2;
            }
            _ => return,
        }
        injured.team = attacker.team;
        attacker.weapon_id = iid as i32;
        injured.holder_id = aid as i32;
        injured.owner = aid as i32;
        attacker.get_weapon_counter += 1;
        attacker.wait_counter = 0;
        return;
    }

    if kind == ITR_HEAL {
        injured.curing_hp = eff.injury + 1000;
        if eff.dvx >= 0 && (eff.dvx as usize) < MAX_FRAMES {
            attacker.frame_id1 = eff.dvx as u32;
        }
        attacker.x_position = injured.x_position;
        attacker.z_position = injured.z_position + 1.0;
        return;
    }

    if kind == ITR_FORCEFIELD {
        if injured_type == TYPE_ATTACK {
            push_item_sound(audio, injured.x, inj_file.weapon_broken_sound_id);
            if inj_s1 == 3005 {
                attacker.shaking = -3;
                injured.flag_eb = 1;
                injured.frame_id1 = 40;
            } else {
                attacker.shaking = -3;
                injured.team = attacker.team;
                injured.owner = attacker.owner;
                injured.flag_eb = 1;
                injured.frame_id1 = 30;
                injured.wait_counter = 0;
                injured.y_accl = 0.0;
                injured.y_velocity = 0.0;
                injured.pic_x_gain = 0.0;
                injured.x_velocity = 0.0;
                injured.z_accl = 0.0;
                injured.z_velocity = 0.0;
                injured.move_counter = aid as u32;
            }
        } else if injured_type == TYPE_CHARACTER {
            attacker.hp = 0;
        }
        return;
    }

    let immune_lift = inj_traits
        .map(|t| t.weapon_physics.immune_to_lift)
        .unwrap_or(false);

    if kind == ITR_FLUTE || (kind == ITR_FLOAT && injured.thrown_injury < 0) {
        if injured_type == TYPE_CHARACTER {
            injured.thrown_injury = -20;
            if injured.clone == -1 && counter_12 == 0 {
                effects.push(CombatEffect::CreditAttack {
                    slot: credit_slot,
                    dmg: 11,
                });
            }
            injured.pic_x_gain = injured.x_velocity / 1.07;
            injured.x_velocity = injured.pic_x_gain;
            injured.z_accl = injured.z_velocity / 1.07;
            injured.z_velocity = injured.z_accl;
            injured.frame_id1 = 182;
            if injured.y > -3 {
                injured.y = -2;
                injured.y_velocity = -6.0;
            }
            if injured.y_velocity > -6.0 {
                injured.y_velocity -= 3.0;
                injured.y_accl = injured.y_velocity;
            }
        } else if matches!(
            injured_type,
            TYPE_LIGHT_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
        ) && !immune_lift
        {
            if inj_s1 != 1000 {
                injured.frame_id1 = 0;
            }
            injured.pic_x_gain = injured.x_velocity / 1.07;
            injured.x_velocity = injured.pic_x_gain;
            injured.z_accl = injured.z_velocity / 1.07;
            injured.z_velocity = injured.z_accl;
            if injured.y > -3 {
                injured.y = -2;
                injured.y_velocity = -6.0;
            }
            if injured.y_velocity > -6.0 {
                injured.y_velocity -= 3.0;
                injured.y_accl = injured.y_velocity;
            }
        } else if injured_type == TYPE_HEAVY_WEAPON {
            if inj_s1 != 2000 {
                injured.frame_id1 = 0;
            }
            injured.pic_x_gain = injured.x_velocity / 1.07;
            injured.x_velocity = injured.pic_x_gain;
            injured.z_accl = injured.z_velocity / 1.07;
            injured.z_velocity = injured.z_accl;
            if injured.y > -3 {
                injured.y = -2;
                injured.y_velocity = -6.0;
            }
            if injured.y_velocity > -6.0 {
                injured.y_velocity -= 2.3;
                injured.y_accl = injured.y_velocity;
            }
        }
        return;
    }

    if kind == ITR_FREEZE {
        if attacker.x <= injured.x + 5 || (injured.x_velocity <= 0.0 && injured.pic_x_gain <= 0.0) {
            if attacker.x < injured.x - 5 && (injured.x_velocity < 0.0 || injured.pic_x_gain < 0.0)
            {
                injured.blocked_left = true;
            }
        } else {
            injured.blocked_right = true;
        }
        if attacker.z <= injured.z + 2 || (injured.z_velocity <= 0.0 && injured.z_accl <= 0.0) {
            if attacker.z < injured.z - 2 && (injured.z_velocity < 0.0 || injured.z_accl < 0.0) {
                injured.blocked_up = true;
            }
        } else {
            injured.blocked_down = true;
        }
        return;
    }

    if kind == ITR_WHIRLWIND_ICE || kind == ITR_WHIRLWIND_WIND {
        if injured_type == TYPE_CHARACTER {
            if kind == ITR_WHIRLWIND_WIND {
                let mut dmg = eff.injury;
                if injured.armor_multiplier > 0 {
                    dmg = (dmg * 100) / (injured.armor_multiplier as i32);
                }
                if injured.hp > 0 && injured.hp <= dmg && injured.clone == -1 {
                    effects.push(CombatEffect::CreditKill { slot: credit_slot });
                }
                injured.hp -= dmg;
                injured.dark_hp -= dmg / 3;
                injured.hp_lost = injured.hp_lost.wrapping_add(dmg as u32);
                if injured.clone == -1 {
                    effects.push(CombatEffect::CreditAttack {
                        slot: credit_slot,
                        dmg: dmg as u32,
                    });
                }
                if let Some(pose) = Pose::of_victim(db, attacker.file_idx, injured.file_idx, ICE) {
                    pose.strike_afresh(injured);
                }
                audio.push(AudioEvent::FixedSound {
                    world_x: injured.x,
                    fixed_id: 14,
                });
                if (eff.vrest as i32) > 0 {
                    injured.vrest_of_objects[aid] = eff.vrest as u8;
                }
                if injured.weapon_type == 2 {
                    if let Some((wid, -2)) = inj_held_weapon {
                        attacker.vrest_of_objects[wid] = 45;
                        injured.weapon_type = 0;
                        injured.vrest_of_objects[wid] = 30;
                        effects.push(CombatEffect::DropHeavyWeapon {
                            weapon_slot: wid,
                            frame_id1: rng.next(0xf4, 6) as u32,
                            y_vel: -1.0,
                        });
                    }
                }
            }
            if kind == ITR_WHIRLWIND_ICE {
                injured.pic_x_gain = if injured.x <= attacker.x {
                    injured.x_velocity + 1.0
                } else {
                    injured.x_velocity - 1.0
                };
                injured.x_velocity = injured.pic_x_gain;
                injured.z_accl = if attacker.z < injured.z {
                    injured.z_velocity - 0.5
                } else {
                    injured.z_velocity + 0.5
                };
                injured.z_velocity = injured.z_accl;
                // Unlike the flute, 0x0042E100 leaves the pose alone here: a victim standing on
                // the ground takes jump frame 212 when frames advance, anyone else keeps going.
                if injured.y > -3 {
                    injured.y = -2;
                    injured.y_velocity = -6.0;
                }
                if injured.y_velocity > -6.0 {
                    injured.y_velocity -= 3.0;
                    injured.y_accl = injured.y_velocity;
                }
            }
        } else if matches!(
            injured_type,
            TYPE_LIGHT_WEAPON | TYPE_THROW_WEAPON | TYPE_DRINK
        ) && !immune_lift
        {
            if inj_s1 != 1000 {
                injured.frame_id1 = 0;
            }
            injured.pic_x_gain = if attacker.x < injured.x {
                injured.x_velocity - 1.0
            } else {
                injured.x_velocity + 1.0
            };
            injured.x_velocity = injured.pic_x_gain;
            injured.z_accl = if attacker.z < injured.z {
                injured.z_velocity - 0.5
            } else {
                injured.z_velocity + 0.5
            };
            injured.z_velocity = injured.z_accl;
            if injured.y > -3 {
                injured.y = -2;
                injured.y_velocity = -6.0;
            }
            if injured.y_velocity > -6.0 {
                injured.y_velocity -= 3.0;
                injured.y_accl = injured.y_velocity;
            }
        } else if injured_type == TYPE_HEAVY_WEAPON {
            if inj_s1 != 2000 {
                injured.frame_id1 = 0;
            }
            injured.pic_x_gain = if attacker.x < injured.x {
                injured.x_velocity - 1.0
            } else {
                injured.x_velocity + 1.0
            };
            injured.x_velocity = injured.pic_x_gain;
            injured.z_accl = if attacker.z < injured.z {
                injured.z_velocity - 0.5
            } else {
                injured.z_velocity + 0.5
            };
            injured.z_velocity = injured.z_accl;
            if injured.y > -3 {
                injured.y = -2;
                injured.y_velocity = -6.0;
            }
            if injured.y_velocity > -6.0 {
                injured.y_velocity -= 2.3;
                injured.y_accl = injured.y_velocity;
            }
        }
    }
}

/// Applies grab positioning including `a7a3cc7`/`99f52ba` `BAT_CHASE_DAT` facing preservation
/// and single-truncation `half_shift` symmetry. `pose` is what `eff` does to the injured.
#[allow(clippy::too_many_arguments)]
fn apply_catch_grab(
    attacker: &mut Object,
    attacker_id: i32,
    att_file: &lf2_data::FileDef,
    injured: &mut Object,
    injured_id: i32,
    inj_file: &lf2_data::FileDef,
    eff: &Itr,
    pose: Pose,
) {
    injured.x_velocity = 0.0;
    attacker.x_velocity = 0.0;
    // preserve_bat_grab_facing (99f52ba): keep incoming heading when bat is already on target x
    if att_file.original_id != BAT_CHASE_DAT || injured.x != attacker.x {
        attacker.facing = if injured.x < attacker.x {
            FACING_LEFT
        } else {
            FACING_RIGHT
        };
    }
    injured.facing = 1 - attacker.facing;

    let c_act = if (eff.catching_act_1 as usize) < MAX_FRAMES {
        eff.catching_act_1
    } else {
        0
    };
    let v_act = pose.frame;
    attacker.frame_id1 = c_act;
    pose.strike(injured);

    let (af_cx, af_cy, att_cpx) = att_file
        .frames
        .get(c_act as usize)
        .map(|f| (f.centerx, f.centery, f.cpoint.x))
        .unwrap_or((0, 0, 0));
    let (vf_cy, inj_cpx) = inj_file
        .frames
        .get(v_act as usize)
        .map(|f| (f.centery, f.cpoint.x))
        .unwrap_or((0, 0));
    // `0x0042E100` looks this one up in the file of whoever catches, for both kinds of catch. Between
    // two editions that would be a frame of something else.
    let named_in = if att_file.guest == inj_file.guest {
        att_file
    } else {
        inj_file
    };
    let vf_cx = (named_in.frames.get(v_act as usize)).map_or(0, |f| f.centerx);

    attacker.x_position = f64::from(attacker.x);
    attacker.y_position = f64::from(attacker.y);

    injured.x_position = if attacker.facing == FACING_RIGHT {
        f64::from((attacker.x - af_cx - vf_cx) + inj_cpx + att_cpx)
    } else {
        f64::from((af_cx + vf_cx + attacker.x - inj_cpx) - att_cpx)
    };
    injured.y_position = f64::from((vf_cy - af_cy) + attacker.y);

    let mut half_shift = (f64::from(injured.x) - injured.x_position) * 0.5;
    // symmetric_bat_grab_shift (99f52ba): truncate relative shift once for symmetrical chained catches
    if att_file.original_id == BAT_CHASE_DAT {
        half_shift = f64::from(half_shift as i32);
    }
    injured.x_position += half_shift;
    attacker.x_position += half_shift;
    injured.x = injured.x_position as i32;
    attacker.x = attacker.x_position as i32;

    attacker.cpoint_catcher = injured_id;
    injured.cpoint_caught = attacker_id;
    attacker.cpoint_hold_timer = 300;
    injured.fall = 0;
}

/// Runs a complete collision + two-pass attack resolution cycle (characters first, then non-characters).
pub fn process_all_attacks(
    pool: &mut ObjectPool,
    db: &AssetDb,
    rng: &mut Lf2Prng,
    visual_rng: &mut VisualRng,
    audio: &mut Vec<AudioEvent>,
    mode: u32,
    counter_12: i32,
) {
    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        let o = &mut pool.slots[i];
        o.successful_attacks = 0;
        o.attackable_distance = 1000;
        o.vulnerable_distance = 1000;
        o.flag_eb = 0;
    }

    crate::entity::world_step_collisions(pool, db, rng, mode);

    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        if let Some(f) = db.file(pool.slots[i].file_idx) {
            if f.obj_type == TYPE_CHARACTER {
                attack_process(
                    pool,
                    db,
                    rng,
                    visual_rng,
                    audio,
                    ObjSlot(i as u16),
                    counter_12,
                );
            }
        }
    }

    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        if let Some(f) = db.file(pool.slots[i].file_idx) {
            if f.obj_type > 0 {
                attack_process(
                    pool,
                    db,
                    rng,
                    visual_rng,
                    audio,
                    ObjSlot(i as u16),
                    counter_12,
                );
            }
        }
    }

    let mut occupied = OccupiedSlots::from(0);
    while let Some(i) = occupied.next(pool) {
        pool.slots[i].successful_attacks = 0;
    }
}

/// Spawns a projectile into the first free slot in `10..400` (`global_t::spawn_projectile`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_projectile(
    pool: &mut ObjectPool,
    db: &AssetDb,
    owner_slot: ObjSlot,
    file_id: u32,
    x: i32,
    y: i32,
    z: i32,
    dvx: f64,
    dvy: f64,
    facing: u8,
) -> Option<ObjSlot> {
    let slot = pool.find_free_slot(10)?;
    let fidx = db.file_idx_by_id(file_id).unwrap_or(FileIdx::NONE);
    let owner_team = pool.get(owner_slot).map(|o| o.team).unwrap_or(0);

    let proj = &mut pool.slots[slot.as_usize()];
    proj.reset();
    proj.file_idx = fidx;
    proj.x_position = f64::from(x);
    proj.y_position = f64::from(y);
    proj.z_position = f64::from(z);
    proj.x = x;
    proj.y = y;
    proj.z = z;
    proj.facing = facing;
    proj.x_velocity = if facing == FACING_LEFT { -dvx } else { dvx };
    proj.y_velocity = dvy;
    proj.owner = owner_slot.0 as i32;
    proj.team = owner_team;
    pool.exists[slot.as_usize()] = true;
    Some(slot)
}

/// Helper re-exported for tests verifying broadphase pair equivalence.
pub fn collect_broadphase_pairs_for_test(
    pool: &mut ObjectPool,
    db: &AssetDb,
) -> Vec<(ObjSlot, ObjSlot)> {
    let mut pairs = Vec::new();
    sweep_broadphase_pairs(pool, db, &mut pairs);
    pairs
}
